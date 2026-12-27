use super::*;
impl Form<'_, '_, '_> {
    fn font_picker(&mut self, selected: &mut String) {
        // Keep the same menu indices across frames, even if the graphics
        // device is recreated. Only installed families are offered.
        static AVAILABLE: std::sync::OnceLock<Vec<&str>> = std::sync::OnceLock::new();
        let options = AVAILABLE.get_or_init(|| {
            let curated = [
                "Segoe UI", "Bahnschrift", "Aptos", "Calibri", "Candara", "Corbel",
                "Century Gothic", "Trebuchet MS", "Verdana", "Tahoma", "Arial",
                "Franklin Gothic Medium", "Gill Sans MT", "Lucida Sans Unicode",
                "Georgia", "Cambria", "Sitka Text", "Constantia", "Palatino Linotype",
                "Garamond", "Book Antiqua", "Times New Roman", "Sylfaen",
                "Ink Free", "Segoe Print", "Comic Sans MS", "Cascadia Mono", "Consolas",
                "Courier New", "Lucida Console", "Ebrima", "Gadugi", "Yu Gothic UI",
                "Microsoft YaHei UI", "Malgun Gothic", "Leelawadee UI", "Nirmala UI",
                "Microsoft Sans Serif", "SimSun", "Meiryo UI",
            ];
            std::iter::once("").chain(curated.into_iter()
                .filter(|f| self.ui.cv.g.font_exists(f)).take(30)).collect()
        });
        let row = self.next();
        let key = id("prefs.font");
        let button = rect(row.right() - 208., row.y + 9., 196., 32.);
        let label = |name: &str| if name.is_empty() { t("Default") } else { name.to_owned() };
        self.label(row, "Font", "", 206.);
        if row.w > 440. {
            self.ui.cv.text("Aa   0123   Pixo", rect(row.x + 122., row.y, row.w - 340., row.h),
                &self.th.text(16.).middle().trim());
        }
        let current = options.iter().position(|&f| f == selected.as_str()).unwrap_or(0);
        if capsule(self.ui, self.th, key, button, &format!("{}  ▾", label(options[current])), Tone::Plain).clicked {
            let items = options.iter().enumerate().map(|(i, name)| {
                let mut item = MenuItem::new(&label(name)).checked(i == current);
                item.preview = Some(self.ui.cv.g.preview_font(name));
                item
            }).collect();
            self.menu.open(self.ui, key, button, items);
        }
        if let Some(&name) = self.menu.picked(key).and_then(|i| options.get(i)) {
            *selected = name.to_owned();
            self.changed = true;
        }
    }

    pub(super) fn settings(&mut self, s: &mut Settings, taken: bool, providers: &mut [providers::KeyField; 3]) {
        self.group(21, "Windows output");
        if self.visible(21, "Playback device") && self.action(
            "Playback device", "Choose speakers, headphones or device enhancements.", "Sound settings",
        ) {
            crate::search_page::launch("ms-settings:sound");
        }
        if self.visible(21, "App volume") && self.action(
            "App volume", "For Audio → Live, send an app to a spare playback device.", "Volume mixer",
        ) {
            crate::search_page::launch("ms-settings:apps-volume");
        }
        self.group(21, "Player and live audio");
        if self.visible(21, "Bypass equalizer") {
            self.toggle("Bypass equalizer", "Skip processing for both local playback and Live.", &mut s.audio_fx.bypass);
        }
        if self.visible(21, "Automatic headroom") {
            let mut auto = !s.audio_fx.manual_gain;
            self.toggle("Automatic headroom", "Lower input gain when boosting bands. Peak limiting stays on.", &mut auto);
            s.audio_fx.manual_gain = !auto;
        }
        if self.visible(21, "Reset audio effects") && self.action(
            "Reset audio effects", "Restore a flat EQ, normal pitch and stereo width.", "Reset",
        ) {
            s.audio_fx = Default::default();
            self.changed = true;
        }
        let fx = &mut s.audio_fx;
        for (label, field, lo, hi, offset) in [
            ("Adaptive bass (dB)", &mut fx.bass, 0., 12., 0.),
            ("Treble (dB)", &mut fx.treble, -12., 12., 0.),
            ("Pitch (semitones)", &mut fx.pitch, -12., 12., 0.),
            ("Preamp (dB)", &mut fx.gain, -18., 6., 0.),
            ("Balance (left to right)", &mut fx.balance, -100., 100., 0.),
            ("Stereo width (%)", &mut fx.width_delta, 0., 200., 100.),
        ] {
            if self.visible(21, label) {
                if let Some(n) = self.number(label, *field as f64 + offset, lo, hi, 1.) {
                    *field = (n - offset) as i8;
                }
            }
        }
        self.group(0, "System");
        if self.visible(0, "Language") {
            self.choice("Language", &mut s.language, &["en", "fr", "ar"]);
        }
        if self.visible(0, "Start with Windows") {
            self.toggle(
                "Start with Windows",
                "Open Pixo when you sign in",
                &mut s.start_with_windows,
            );
        }
        if self.visible(0, "Always keep running") {
            self.toggle(
                "Always keep running",
                "Recover after a crash or sleep",
                &mut s.keep_running,
            );
        }
        if self.visible(0, "Battery mode") {
            self.toggle(
                "Battery mode",
                "Reduce animation work on battery power",
                &mut s.eco_on_battery,
            );
        }
        if self.visible(0, "Hide from screen sharing") {
            self.toggle(
                "Hide from screen sharing",
                "Exclude the notch from supported screen captures",
                &mut s.hide_from_capture,
            );
        }
        self.group(0, "Notch animation");
        for (label, seconds) in [
            ("Opening duration", &mut s.notch_open_seconds),
            ("Closing duration", &mut s.notch_close_seconds),
        ] {
            if self.visible(0, label) {
                if let Some(value) = self.number(label, seconds.clamp(0.1, 2.0), 0.1, 2.0, 0.05) {
                    *seconds = value;
                }
            }
        }
        self.group(0, "Home & devices");
        if self.visible(0, "Wireless device batteries") {
            self.toggle(
                "Wireless device batteries",
                "Use BatteryHub for supported USB receivers",
                &mut s.device_hub,
            );
        }
        if self.visible(0, "Hints on hover") {
            self.toggle("Hints on hover", "", &mut s.hover_hints);
        }

        if self.visible(1, "Check for updates automatically") {
            self.toggle("Check for updates automatically", "", &mut s.check_updates);
        }

        self.group(0, "Units");
        if self.visible(0, "Hardware temperature") {
            self.choice("Hardware temperature", &mut s.temp_unit, &["c", "f"]);
        }
        if self.visible(0, "Weather wind speed") {
            self.choice("Weather wind speed", &mut s.wind_unit, &["auto", "kmh", "mph", "ms", "kn"]);
        }
        if self.visible(2, "Font") {
            self.font_picker(&mut s.notch_font);
        }
        self.group(2, "Layout");
        if self.visible(2, "Closed shape") {
            // Older profiles only saved the island toggle. Display the same
            // shape as the live preview without rewriting the profile on open.
            let mut shape = match s.closed_style.as_str() {
                "notch" | "capsule" | "line" => s.closed_style.clone(),
                _ if s.island_look => "capsule".into(),
                _ => "notch".into(),
            };
            if self.choice("Closed shape", &mut shape, &["notch", "capsule", "line"]) {
                s.island_look = shape == "capsule";
                s.closed_style = shape;
            }
        }
        if self.visible(2, "Notch size") {
            if self.choice(
                "Notch size",
                &mut s.notch_size,
                &["small", "standard", "large", "xl"],
            ) {
                s.notch_width = 0.;
                s.notch_height = 0.;
            }
        }
        if self.visible(2, "Open panel size") {
            self.choice(
                "Open panel size",
                &mut s.panel_size,
                &["compact", "standard", "large", "xl"],
            );
        }
        let slide_hint = "Animation defaults to sliding. Turn off to fade.";
        if self.visible(2, "Slide between pages") || self.visible(2, slide_hint) {
            self.toggle("Slide between pages", slide_hint, &mut s.page_slide);
        }
        if self.visible(2, "Opacity (%)") {
            if let Some(v) = self.number("Opacity (%)", s.body_opacity as f64, 40., 100., 5.) {
                s.body_opacity = v as i32;
            }
        }
        let line = s.closed_style == "line";
        self.idle_settings(s);
        self.group(2, "Dimensions");
        let sizes = crate::shape::Sizes::from(s);
        if self.page == 2 && self.query.is_empty() {
            self.shape_preview(s, sizes);
        }
        if !line && self.page == 2 && self.query.is_empty() && s.idle_info() {
            self.adjust_readings(s);
        }
        use crate::shape::{MIN_WIDTH, MAX_WIDTH, MIN_HEIGHT, MAX_HEIGHT, MIN_LINE, MAX_LINE};
        if !line && self.visible(2, "Custom notch width") {
            if let Some(v) = self.number("Custom notch width", sizes.idle.w as f64, MIN_WIDTH as f64, MAX_WIDTH as f64, 1.)
            {
                s.notch_width = v;
            }
        }
        if !line && self.visible(2, "Custom notch height") {
            if let Some(v) = self.number("Custom notch height", sizes.idle.h as f64, MIN_HEIGHT as f64, MAX_HEIGHT as f64, 1.)
            {
                s.notch_height = v;
            }
        }
        if !line && (s.notch_width>0. || s.notch_height>0.) && self.visible(2,"Reset dimensions") {
            if self.action("Reset dimensions","Use the selected size preset again.","Reset") {
                s.notch_width=0.;
                s.notch_height=0.;
                self.changed=true;
            }
        }
        if sizes.style==crate::shape::ClosedStyle::Capsule && self.visible(2, "Island gap") {
            if let Some(v) = self.number("Island gap", s.edge_gap as f64, 0., 20., 1.) {
                s.edge_gap = v;
            }
        }
        if line && self.visible(2, "Line length") {
            if let Some(v) = self.number("Line length", s.line_length as f64, MIN_WIDTH as f64, MAX_WIDTH as f64, 1.) {
                s.line_length = v;
            }
        }
        if line && self.visible(2, "Line thickness") {
            if let Some(v) = self.number("Line thickness", s.line_thickness as f64, MIN_LINE as f64, MAX_LINE as f64, 0.5) {
                s.line_thickness = v;
            }
        }
        if line && self.visible(2, "Line gap") {
            if let Some(v) = self.number("Line gap", s.line_gap as f64, 0., 20., 1.) {
                s.line_gap = v;
            }
        }
        if self.visible(2, "Horizontal offset") {
            if let Some(v) = self.number("Horizontal offset", s.pos_x as f64, -1., 1., 0.05) {
                s.pos_x = v;
            }
        }
        if line && self.visible(2, "Progress on the line") {
            self.toggle("Progress on the line", "", &mut s.line_progress);
        }
        if self.visible(2, "Island style") {
            self.choice(
                "Island style",
                &mut s.island_style,
                &["classic", "horizon", "mercury", "eclipse"],
            );
        }
        if self.visible(2, "Face outfit") {
            self.choice("Face outfit", &mut s.face_outfit,
                &["auto", "none", "beanie", "cap", "party", "crown", "santa", "witch"]);
            if self.area.w >= 400. {
                let date = pixo_core::time::local_now();
                let hat = crate::outfit::current(&s.face_outfit, date.month, date.day);
                let b = rect(self.area.right() - 216., self.y - 42., 42., 32.);
                crate::face::draw(self.ui, self.th, b, false, 0., hat, &Default::default());
            }
        }
        if self.visible(2, "Show Pixo’s face") {
            self.toggle("Show Pixo’s face", "", &mut s.notch_face);
        }

        self.group(2, "Activity and navigation");
        if self.visible(2, "Battery on Home") {
            self.toggle("Battery on Home", "", &mut s.show_battery_tile);
        }
        if self.visible(2, "Show the Wi-Fi name") {
            self.toggle("Show the Wi-Fi name", "", &mut s.show_wifi_name);
        }
        if self.visible(2, "Show magnifier") {
            self.toggle(
                "Show magnifier",
                "Quick access beside the clock",
                &mut s.search_button,
            );
        }
        if self.visible(2, "Show all page icons") {
            if self.th.is_neon() {
                self.info("Show all page icons", "Neon shows every enabled page. Choose them in Pages.");
            } else {
                self.toggle("Show all page icons", "", &mut s.show_all_page_icons);
            }
        }
        if self.visible(2, "Minimal when idle") {
            self.toggle("Minimal when idle", "", &mut s.minimal_when_idle);
        }
        if self.visible(2, "Slim over windows") {
            self.toggle("Slim over windows", "", &mut s.slim_over_windows);
        }
        if self.visible(2, "Music activity") {
            self.toggle("Music activity", "", &mut s.show_media_activity);
        }
        if self.visible(2, "Compact while resting") {
            self.toggle("Compact while resting", "", &mut s.compact_when_resting);
        }
        self.salat_clocks(s);

        if self.page == 3 && self.query.is_empty() {
            self.themes(s);
        } else if self.visible(3, "Theme") {
            if self.choice(
                "Theme",
                &mut s.theme,
                &[
                    "mono", "original", "minimal", "neon", "liquid", "crystal", "abyss", "g6",
                    "coffee",
                ],
            ) {
                s.neon = s.theme == "neon";
            }
        }
        self.particles(s);
        self.theme_colors(s);
        self.group(MUSIC_PAGE, "Music");
        if self.visible(MUSIC_PAGE, "Animated visualizer") {
            self.toggle("Animated visualizer", "", &mut s.animated_visualizer);
        }
        if self.visible(MUSIC_PAGE, "Music visualization") {
            self.choice(
                "Music visualization",
                &mut s.music_wave,
                &[
                    "ribbon", "pillars", "bounce", "pulse", "mirror", "silk", "spikes", "dots",
                ],
            );
        }
        if self.visible(MUSIC_PAGE, "Cover art background") {
            self.toggle("Cover art background", "", &mut s.music_cover_bg);
        }
        if self.visible(MUSIC_PAGE, "Background blur") {
            if let Some(v) = self.number("Background blur", s.music_bg_blur as f64, 0., 100., 5.) {
                s.music_bg_blur = v as i32;
            }
        }
        if self.visible(MUSIC_PAGE, "Background clarity") {
            if let Some(v) =
                self.number("Background clarity", s.music_bg_clear as f64, 0., 100., 5.)
            {
                s.music_bg_clear = v as i32;
            }
        }

        if self.visible(MUSIC_PAGE, "Online lyrics") {
            self.toggle("Online lyrics", "Look up lyrics using the song title and artist", &mut s.lyrics_online);
        }
        if self.visible(MUSIC_PAGE, "Music view") {
            if s.lyrics_online {
                self.choice("Music view", &mut s.music_view, &["lyrics", "stage", "cover", "disc"]);
            } else {
                let mut local = if s.music_view == "disc" { "disc" } else { "cover" }.to_string();
                if self.choice("Music view", &mut local, &["cover", "disc"]) {
                    s.music_view = local;
                }
            }
        }
        if self.visible(MUSIC_PAGE, "Lyrics size") {
            self.choice("Lyrics size", &mut s.music_size, &["s", "m", "l"]);
        }
        if self.visible(MUSIC_PAGE, "Show time remaining") {
            self.toggle("Show time remaining", "Show time left in the song instead of its duration", &mut s.music_remaining);
        }
        if self.visible(MUSIC_PAGE, "Music seek step (seconds)") {
            if let Some(v) = self.number("Music seek step (seconds)", s.music_seek_step as f64, 1., 60., 1.) {
                s.music_seek_step = v as i32;
            }
        }
        self.sounds(s);

        if self.visible(5, "Open on hover") {
            self.toggle("Open on hover", "Expand the notch when the pointer rests on it", &mut s.hover_to_open);
        }
        if self.visible(5, "Hide in full screen") {
            self.toggle("Hide in full screen", "", &mut s.hide_in_fullscreen);
        }
        self.game_overlay(s);
        self.group(5, "Activity and navigation");
        if self.visible(5, "Drop files on the notch") {
            self.toggle("Drop files on the notch", "", &mut s.shelf_drop);
        }
        if self.visible(5, "Clipboard history") {
            self.toggle("Clipboard history", "Keep copied items on this PC", &mut s.clip_history_on);
        }
        if self.visible(5, "Saved clipboard texts") {
            if let Some(v) = self.number(
                "Saved clipboard texts",
                s.clip_keep_texts as f64,
                1.,
                500.,
                5.,
            ) {
                s.clip_keep_texts = v as i32;
            }
        }
        self.group(5, "Focus timer");
        if self.visible(5, "Focus minutes") {
            if let Some(v) = self.number("Focus minutes", s.timer_focus_min as f64, 1., 120., 1.) {
                s.timer_focus_min = v as i32;
            }
        }
        if self.visible(5, "Break minutes") {
            if let Some(v) = self.number("Break minutes", s.timer_break_min as f64, 1., 60., 1.) {
                s.timer_break_min = v as i32;
            }
        }
        if self.visible(5, "Long break minutes") {
            if let Some(v) = self.number(
                "Long break minutes",
                s.timer_long_break_min as f64,
                1.,
                90.,
                1.,
            ) {
                s.timer_long_break_min = v as i32;
            }
        }
        if self.visible(5, "Focus rounds") {
            if let Some(v) = self.number("Focus rounds", s.timer_rounds as f64, 2., 6., 1.) {
                s.timer_rounds = v as i32;
            }
        }

        if self.visible(5, "Auto-start next timer") {
            self.choice("Auto-start next timer", &mut s.timer_auto_next, &["off", "breaks", "both"]);
        }

        self.group(6, "Launcher");
        if self.visible(6, "Open search") {
            self.choice(
                "Open search",
                &mut s.search_hotkey,
                &[
                    "alt-space",
                    "ctrl-space",
                    "ctrl-alt-space",
                    "win-alt-space",
                    "off",
                ],
            );
        }
        if self.visible(6, "Frequent apps") {
            self.toggle("Frequent apps", "", &mut s.search_frequent);
        }
        if self.visible(6, "Recent searches") {
            self.toggle("Recent searches", "", &mut s.search_recent);
        }
        if self.visible(6, "Show suggestions") {
            self.toggle("Show suggestions", "", &mut s.search_try);
        }
        self.group(6, "Search sources");
        if self.visible(6, "Search the whole PC") {
            self.toggle("Search the whole PC", "", &mut s.search_whole_pc);
        }
        if self.visible(6, "Words inside documents") {
            self.toggle("Words inside documents", "Use the Windows index when searching the whole PC", &mut s.search_inside_files);
        }
        if self.visible(6, "Open windows") {
            self.toggle("Open windows", "Switch to windows by title or app name", &mut s.search_windows);
        }
        if self.visible(6, "Clipboard and shelf") {
            self.toggle("Clipboard and shelf", "Find copied text and saved items locally", &mut s.search_clipboard);
        }
        if self.visible(6, "Include commands") {
            self.toggle("Include commands", "", &mut s.search_commands);
        }
        if self.visible(6, "Learn from selections") {
            self.toggle("Learn from selections", "", &mut s.search_learn);
        }
        self.group(6, "Web and browser");
        if self.visible(6, "Web search engine") {
            self.choice(
                "Web search engine",
                &mut s.search_engine,
                &["google", "bing", "duckduckgo", "brave"],
            );
        }

        if self.visible(6, "Browser assistant") {
            self.choice(
                "Browser assistant",
                &mut s.search_assistant,
                &["chatgpt", "claude", "perplexity", "copilot", "off"],
            );
        }

        if self.visible(7, "Enable AI chat") {
            self.toggle("Enable AI chat", "", &mut s.ai_chat);
        }
        if self.visible(7, "AI provider") {
            if self.choice("AI provider", &mut s.ai_provider, &["gemini", "openrouter"]) {
                pixo_ai::keys::choose(&s.ai_provider);
            }
        }
        self.connections(s, providers);
        if self.visible(7, "AI personality") {
            self.choice("AI personality", &mut s.ai_personality, &["companion", "professional", "cyber"]);
        }
        if self.visible(7, "Expression intensity (%)") {
            if let Some(value) = self.number("Expression intensity (%)", s.ai_expression as f64, 0., 100., 5.) {
                s.ai_expression = value as i32;
            }
        }
        if self.visible(7, "Chat face sounds") {
            self.toggle("Chat face sounds", "Uses the volume and voice in Sounds.", &mut s.ai_face_sounds);
        }
        self.group(7, "Knowledge & tools");
        if self.visible(7, "AI creativity") {
            self.choice("AI creativity", &mut s.ai_creativity, &["precise", "balanced", "creative"]);
        }
        if self.visible(7, "Preferred web search engine") {
            self.choice("Preferred web search engine", &mut s.ai_search_engine, &["google", "brave", "duckduckgo"]);
        }
        if self.visible(7, "AI memory") {
            self.toggle(
                "AI memory",
                "Include relevant saved memories with requests to your AI provider.",
                &mut s.ai_memory,
            );
        }
        if self.visible(7, "AI tools") {
            self.toggle(
                "AI tools",
                "Allow Pixo to share requested local results with your AI provider.",
                &mut s.ai_tools,
            );
        }
        if self.visible(7, "Web search") {
            self.toggle(
                "Web search",
                "Allow search queries to go to a web search service.",
                &mut s.ai_web,
            );
        }
        self.group(7, "Voice");
        if self.visible(7, "Voice input") {
            self.toggle(
                "Voice input",
                "Use the microphone button or Ctrl+M.",
                &mut s.ai_voice,
            );
        }
        if self.visible(7, "Speech recognition") {
            self.choice(
                "Speech recognition",
                &mut s.ai_voice_engine,
                &["auto", "local", "ai"],
            );
        }
        if self.visible(7, "Offline speech model") {
            self.choice(
                "Offline speech model",
                &mut s.ai_voice_model,
                &["fast", "accurate"],
            );
        }
        if self.visible(7, "Speech language") {
            self.text("Speech language", &mut s.ai_voice_language);
        }
        if self.visible(7, "Send after dictation") {
            self.toggle(
                "Send after dictation",
                "Applies when review is off.",
                &mut s.ai_voice_send,
            );
        }
        if self.visible(7, "Review dictation") {
            self.toggle(
                "Review dictation",
                "Check the words before sending.",
                &mut s.ai_voice_double_check,
            );
        }
        if self.visible(7, "Read aloud") {
            self.choice("Read aloud", &mut s.ai_speak, &["never", "voice", "always"]);
        }
        if self.visible(7, "Reading voice") {
            if let Some(voices) = crate::speech::voices() {
                let names: Vec<&str> = std::iter::once("").chain(voices.iter().map(|(_, name)| name.trim_start_matches("Microsoft "))).collect();
                let mut value = voices.iter().find(|(id,_)|id.eq_ignore_ascii_case(&s.ai_voice_id))
                    .map(|(_,name)|name.trim_start_matches("Microsoft ").to_owned()).unwrap_or_default();
                if self.choice("Reading voice", &mut value, &names) {
                    s.ai_voice_id = voices.iter().find(|(_,name)|name.trim_start_matches("Microsoft ") == value)
                        .map(|(id,_)|id.clone()).unwrap_or_default();
                }
            } else {
                let b=self.next();
                self.label(b, "Reading voice", "Looking for installed voices", 0.);
                self.ui.wake_in(0.2);
            }
        }
        if self.visible(7, "Speaking rate") {
            if let Some(v) = self.number("Speaking rate", s.ai_voice_rate, 0.5, 2., 0.05) {
                s.ai_voice_rate = v;
            }
        }
        if self.visible(7, "Keep chat window on top") {
            self.toggle(
                "Keep chat window on top",
                "Applies to the separate AI window.",
                &mut s.ai_pop_topmost,
            );
        }
        self.group(7, "History & answers");
        if self.visible(7, "Continue recent chat") {
            self.toggle("Continue recent chat", "Questions from Search continue the active chat for 30 minutes.", &mut s.ai_continue);
        }
        if self.visible(7, "Save chat history") {
            self.toggle("Save chat history", "", &mut s.ai_history);
        }
        if self.visible(7, "Keep history (days)") {
            if let Some(v) = self.number("Keep history (days)", s.ai_keep_days as f64, 0., 365., 1.)
            {
                s.ai_keep_days = v as i32;
            }
        }
        if self.visible(7, "Answer style") {
            self.choice(
                "Answer style",
                &mut s.ai_style,
                &["brief", "balanced", "detailed"],
            );
        }
        if self.visible(7, "Custom instructions") {
            self.text("Custom instructions", &mut s.ai_instructions);
        }

        self.group(8, "Call controls");
        if self.visible(8, "Open Calls during a call") {
            self.toggle("Open Calls during a call", "", &mut s.calls_open_on_call);
        }
        if self.visible(8, "Call shortcuts") {
            self.toggle("Call shortcuts", "", &mut s.call_shortcuts);
        }
        if self.visible(8, "Call buttons") {
            self.toggle("Call buttons", "", &mut s.call_buttons);
        }
        self.group(8, "During calls");
        if self.visible(8, "Pause music on calls") {
            self.toggle("Pause music on calls", "", &mut s.call_pause_music);
        }
        if self.visible(8, "Lower other apps") {
            self.toggle("Lower other apps", "Keep this percentage of each app’s original volume", &mut s.call_quiet_others);
        }
        if self.visible(8, "Other apps volume (%)") || self.visible(8, "Other apps volume") {
            self.volume("Other apps volume (%)", &mut s.call_quiet_level, 100, !s.call_quiet_others, false);
        }
        if self.visible(8, "Focus on calls") {
            self.toggle("Focus on calls", "", &mut s.call_focus);
        }
        if self.visible(8, "Warn when speaking on mute") {
            self.toggle("Warn when speaking on mute", "", &mut s.muted_talk_warning);
        }
        if self.visible(8, "Hide desktop icons when presenting") {
            self.toggle(
                "Hide desktop icons when presenting",
                "",
                &mut s.presenter_hides_icons,
            );
        }
        if self.visible(8, "Remember calls") {
            self.toggle("Remember calls", "", &mut s.call_history);
        }

        self.group(9, "Files and quality");
        if self.visible(9, "Download folder") {
            self.text("Download folder", &mut s.dl_folder);
        }
        if self.visible(9, "Default download format") {
            self.choice(
                "Default download format",
                &mut s.dl_kind,
                &["auto", "video", "audio", "images", "page", "file"],
            );
        }
        if self.visible(9, "Video quality") {
            self.choice(
                "Video quality",
                &mut s.dl_quality,
                &["best", "2160", "1440", "1080", "720", "480"],
            );
        }
        if self.visible(9, "Audio format") {
            self.choice("Audio format", &mut s.dl_audio, &["mp3", "m4a"]);
        }
        if self.visible(9, "Web page format") {
            self.choice("Web page format", &mut s.dl_page, &["pdf", "html"]);
        }
        self.group(9, "Download behaviour");
        if self.visible(9, "Simultaneous downloads") {
            if let Some(v) = self.number("Simultaneous downloads", s.dl_at_once as f64, 1., 4., 1.)
            {
                s.dl_at_once = v as i32;
            }
        }
        if self.visible(9, "After downloading") {
            self.choice(
                "After downloading",
                &mut s.dl_then,
                &["nothing", "open", "folder"],
            );
        }
        if self.visible(9, "Large images only") {
            self.toggle("Large images only", "", &mut s.dl_large_images);
        }
        if self.visible(9, "Download notifications") {
            self.toggle("Download notifications", "", &mut s.dl_notify);
        }
        if self.visible(9, "Download entire playlists") || self.visible(9, "Playlists on other sites") {
            self.toggle("Playlists on other sites", "YouTube playlists download in full. Video links save one video.", &mut s.dl_playlist);
        }

        self.group(10, "Receiving");
        if self.visible(10, "Incoming files") {
            self.text("Incoming files", &mut s.phone_folder);
        }
        if self.visible(10, "After receiving a file") {
            self.choice("After receiving a file", &mut s.phone_open, &["nothing","folder","open"]);
        }
        if self.visible(10, "Copy incoming text") {
            self.toggle("Copy incoming text", "Replace the Windows clipboard with received text", &mut s.phone_copy_text);
        }
        if self.visible(10, "Open incoming links") {
            self.toggle("Open incoming links", "Automatically open links sent by a paired phone", &mut s.phone_open_links);
        }
        self.group(10, "Connection and pairing");
        if self.visible(10, "Show local address") {
            self.toggle("Show local address", "", &mut s.phone_show_address);
        }
        if self.visible(10, "Transfer notifications") {
            self.toggle("Transfer notifications", "", &mut s.phone_notify);
        }
        if self.visible(10, "Stop after minutes") {
            if let Some(v) = self.number(
                "Stop after minutes",
                s.phone_stop_after as f64,
                0.,
                240.,
                5.,
            ) {
                s.phone_stop_after = v as i32;
            }
        }
        if self.visible(10, "Remember pairing code") {
            self.toggle("Remember pairing code", "Reuse the same private link between sessions", &mut s.phone_keep_code);
            if !s.phone_keep_code && !s.phone_token.is_empty() {
                s.phone_token.clear();
                self.changed = true;
            }
        }

        self.group(11, "Output");
        if self.visible(11, "Save results") {
            self.choice(
                "Save results",
                &mut s.toolbox_save_to,
                &["beside", "downloads", "folder"],
            );
        }
        if self.visible(11, "Custom output folder") {
            self.text("Custom output folder", &mut s.toolbox_folder);
        }
        if self.visible(11, "After converting") {
            self.choice(
                "After converting",
                &mut s.toolbox_then,
                &["nothing", "open", "folder"],
            );
        }
        if self.visible(11, "Copy extracted text") {
            self.toggle("Copy extracted text", "", &mut s.toolbox_copy_text);
        }
        self.group(11, "Quality and format");
        if self.visible(11, "Image quality") {
            self.choice(
                "Image quality",
                &mut s.toolbox_picture_quality,
                &["small", "balanced", "best"],
            );
        }
        if self.visible(11, "Conversion quality") {
            self.choice(
                "Conversion quality",
                &mut s.toolbox_video_quality,
                &["small", "balanced", "best"],
            );
        }
        if self.visible(11, "GIF seconds") {
            if let Some(v) = self.number("GIF seconds", s.toolbox_gif_seconds as f64, 1., 60., 1.) {
                s.toolbox_gif_seconds = v as i32;
            }
        }
        if self.visible(11, "GIF frame rate") {
            if let Some(v) = self.number("GIF frame rate", s.toolbox_gif_fps as f64, 1., 30., 1.) {
                s.toolbox_gif_fps = v as i32;
            }
        }
        if self.visible(11, "GIF width") {
            if let Some(v) = self.number("GIF width", s.toolbox_gif_width as f64, 120., 1920., 40.)
            {
                s.toolbox_gif_width = v as i32;
            }
        }
        self.group(11, "History and suggestions");
        if self.visible(11, "Offer copied files") {
            self.toggle("Offer copied files", "", &mut s.toolbox_offer_copied);
        }
        if self.visible(11, "Show recent conversions") {
            self.toggle("Show recent conversions", "", &mut s.toolbox_show_recent);
        }
        if self.visible(11, "Keep conversion history") {
            self.toggle("Keep conversion history", "", &mut s.toolbox_keep);
        }
        if self.visible(11, "Include Toolbox in drop actions") {
            self.toggle(
                "Include Toolbox in drop actions",
                "",
                &mut s.toolbox_in_drop,
            );
        }

        self.group(12, "Notification history");
        if self.visible(12, "Show notifications") {
            self.toggle("Show notifications", "", &mut s.notification_alerts);
        }
        if self.visible(12, "Windows notifications Discord WhatsApp Chrome Brave Edge messages") {
            let blocked = pixo_notify::permissions::blocked_senders();
            let help = blocked.as_deref().unwrap_or("Check app alerts in Windows and site permissions in your browser.");
            if self.action("Windows notifications", help, "Open settings") {
                let _ = std::process::Command::new("explorer.exe")
                    .arg("ms-settings:notifications")
                    .spawn();
            }
        }
        if self.visible(12, "Keep notifications (days)") {
            let mut days = s.notif_keep_days.to_string();
            if self.choice("Keep notifications (days)", &mut days, &["7", "14", "30", "90"]) {
                s.notif_keep_days = days.parse().unwrap_or(14);
            }
        }
        if self.visible(12, "Later hides for (hours)") {
            let mut hours = s.snooze_hours.to_string();
            if self.choice("Later hides for (hours)", &mut hours, &["1", "3", "8"]) {
                s.snooze_hours = hours.parse().unwrap_or(3);
            }
        }
        self.group(12, "Alert types");
        if self.visible(12, "Script notices") {
            self.toggle(
                "Script notices",
                "Allow local scripts to show messages with --notify.",
                &mut s.script_notices,
            );
        }
        if self.visible(12, "Quiet alerts") {
            self.toggle("Quiet alerts", "", &mut s.calm_alerts);
        }
        if self.visible(12, "System alerts") {
            self.toggle("System alerts", "", &mut s.system_alerts);
        }
        if self.visible(12, "App launch alerts") {
            self.toggle("App launch alerts", "", &mut s.app_launch_alerts);
        }
        if self.visible(12, "Clipboard alerts") {
            self.toggle("Clipboard alerts", "", &mut s.clipboard_alerts);
        }
        self.group(12, "Reminders");
        if self.visible(12, "Battery drain") {
            self.toggle("Battery drain", "", &mut s.smart_battery_drain);
        }
        if self.visible(12, "Charging reminders") {
            self.toggle("Charging reminders", "", &mut s.smart_charge_reminder);
        }
        if self.visible(12, "Connection notices") {
            self.toggle("Connection notices", "", &mut s.smart_connection);
        }
        if self.visible(12, "Download alerts") {
            self.toggle("Download alerts", "", &mut s.smart_downloads);
        }
        if self.visible(12, "Break reminders") {
            self.toggle("Break reminders", "", &mut s.smart_breaks);
        }
        if self.visible(12, "Minutes between breaks") {
            if let Some(v) = self.number(
                "Minutes between breaks",
                s.break_minutes as f64,
                5.,
                240.,
                5.,
            ) {
                s.break_minutes = v as i32;
            }
        }
        self.group(12, "Hardware limits");
        if self.visible(12, "Hardware warnings") {
            self.toggle("Hardware warnings", "", &mut s.strain_warnings);
        }
        if self.visible(12, "CPU usage warning") {
            self.toggle("CPU usage warning", "", &mut s.strain_cpu);
        }
        if self.visible(12, "CPU limit (%)") {
            if let Some(v) = self.number("CPU limit (%)", s.strain_cpu_line as f64, 5., 100., 5.) {
                s.strain_cpu_line = v;
            }
        }
        if self.visible(12, "GPU usage warning") {
            self.toggle("GPU usage warning", "", &mut s.strain_gpu);
        }
        if self.visible(12, "GPU limit (%)") {
            if let Some(v) = self.number("GPU limit (%)", s.strain_gpu_line as f64, 5., 100., 5.) {
                s.strain_gpu_line = v;
            }
        }
        if self.visible(12, "Memory warning") {
            self.toggle("Memory warning", "", &mut s.strain_ram);
        }
        if self.visible(12, "Memory limit (%)") {
            if let Some(v) = self.number("Memory limit (%)", s.strain_ram_line as f64, 5., 100., 5.)
            {
                s.strain_ram_line = v;
            }
        }
        if self.visible(12, "CPU temperature warning") {
            self.toggle("CPU temperature warning", "Uses the system thermal zone reported by Windows", &mut s.strain_cpu_temp);
        }
        if self.visible(12, "CPU limit (°C)") {
            if let Some(v) = self.number(
                "CPU limit (°C)",
                s.strain_cpu_temp_line as f64,
                30.,
                110.,
                1.,
            ) {
                s.strain_cpu_temp_line = v;
            }
        }
        if self.visible(12, "GPU temperature warning") {
            self.toggle("GPU temperature warning", "", &mut s.strain_gpu_temp);
        }
        if self.visible(12, "GPU limit (°C)") {
            if let Some(v) = self.number(
                "GPU limit (°C)",
                s.strain_gpu_temp_line as f64,
                30.,
                110.,
                1.,
            ) {
                s.strain_gpu_temp_line = v;
            }
        }


        if self.visible(15, "AI spending alerts") {
            self.toggle("AI spending alerts", "", &mut s.ai_alerts);
        }
        if self.visible(15, "Daily budget") {
            if let Some(v) = self.number("Daily budget", s.ai_day_budget as f64, 0., 10000., 0.5) {
                s.ai_day_budget = v;
            }
        }
        if self.visible(15, "Monthly budget") {
            if let Some(v) = self.number("Monthly budget", s.ai_month_budget as f64, 0., 10000., 1.)
            {
                s.ai_month_budget = v;
            }
        }
        if self.page == 6 && taken && self.query.is_empty() {
            self.info(
                "Shortcut already in use",
                "Choose another combination or use the magnifier.",
            );
        }
    }
}
