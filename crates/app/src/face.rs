//! Idle companion. The 15 DIP silhouette and blink timings follow NotchFace.
mod accessories;
mod arrival;
mod personality;
pub(crate) use personality::preview;
use personality::{Character, Profile};
mod expression;
mod header;
pub(crate) use header::Scene;
use pixo_kit::Theme;
use pixo_ui::{id, pt, rect, rgb, stop, Paint, Rect, Stroke, Ui};
use std::sync::OnceLock;

fn silhouette() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        use std::fmt::Write;
        let mut path = String::new();
        let sp = |x: f64| x.signum() * x.abs().powf(0.78);
        for i in 0..64 {
            let (s, c) = (std::f64::consts::TAU * i as f64 / 64.).sin_cos();
            let _ = write!(
                path,
                "{} {:.4} {:.4} ",
                if i == 0 { "M" } else { "L" },
                9.3 * sp(c) * (1. + 0.05 * s),
                7.5 * sp(s)
            );
        }
        path.push('Z');
        path
    })
}
const PERIOD: f64 = 4.7;
// Variable intervals and an occasional double blink. Sleep until the next
// eyelid movement, even when the chat is visible but otherwise at rest.
fn chat_blink(t: f64) -> (f64, f64) {
    let phase = (t + 1.).rem_euclid(24.);
    let mut last = 0.;
    for next in [4.2, 9.9, 10.25, 14.1, 17.65, 24.] {
        if phase < next {
            return (phase - last, next - phase);
        }
        last = next;
    }
    (0., 4.2)
}

fn openness(u: f64) -> f32 {
    if u >= 0.2 {
        return 1.;
    }
    let x = if u < 0.07 {
        1. - u / 0.07
    } else {
        (u - 0.07) / 0.13
    };
    (0.06 + 0.94 * x * x * (3. - 2. * x)) as f32
}
pub fn bounds(body: Rect) -> Rect {
    rect(body.cx() - 13., body.cy() - 10., 26., 20.)
}
// App timestamps are finite. A never-seen event needs no extra tag or heap entry.
#[derive(Clone, Copy)]
struct Stamp(f64);
impl Default for Stamp {
    fn default() -> Self {
        Self(f64::NEG_INFINITY)
    }
}

#[derive(Default)]
pub struct Reactions {
    profile: Profile,
    resting: bool,
    scene: Option<Scene>,
    entered: Stamp,
    blend: std::cell::Cell<expression::Blend>,
    pokes: [Stamp; 2],
    active: Option<(&'static str, f64, f64)>,
    pub hovered: bool,
    pub thinking: bool,
    listening: bool,
    talking: bool,
    awaiting: bool,
    last_text: Stamp,
    last_hover: Stamp,
    welcome: Stamp,
    heard: Option<f64>,
    chat: Option<ChatStyle>,
    input_gaze: Option<f32>,
    searching: bool,
    file_scan: Stamp,
    drag: Option<(f32, f32)>,
    speech: Option<f32>,
    arrival: Option<arrival::Arrival>,
}

#[derive(Clone, Copy)]
struct ChatStyle {
    professional: bool,
    cyber: bool,
    intensity: f32,
    quiet: bool,
}

impl Reactions {
    pub fn configure(&mut self, settings: &pixo_core::settings::Settings) {
        self.profile = Profile::new(settings, &settings.face_personality);
    }
    pub fn set_resting(&mut self, resting: bool, now: f64) -> bool {
        if self.resting == resting {
            return false;
        }
        self.resting = resting;
        // Let an alert or a drop finish. Sleep is a stable pose with no recurring timer.
        if self.profile.frequency > 0
            && self.drag.is_none()
            && self.active.is_none_or(|(mood, start, len)| {
                matches!(mood, "doze" | "wake") || now >= start + len
            })
        {
            self.active = Some(if resting {
                ("doze", now, 0.82)
            } else {
                ("wake", now, 0.72)
            });
        }
        true
    }

    pub fn configure_chat(&mut self, settings: &pixo_core::settings::Settings) {
        self.configure(settings);
        let professional = settings.ai_personality == "professional";
        self.chat = Some(ChatStyle {
            professional,
            cyber: settings.ai_personality == "cyber",
            intensity: settings.ai_expression.clamp(0, 100) as f32
                * if professional { 0.0035 } else { 0.01 },
            quiet: !settings.ai_face_sounds || !settings.face_sounds || !settings.notch_face,
        });
    }
    pub fn track_input(&mut self, chars: usize, searching: bool) {
        self.input_gaze = (chars > 0).then_some((chars.min(40) as f32 / 40. - 0.5) * 0.68);
        self.searching = searching;
    }
    pub fn file_search(&mut self, pending: bool, now: f64) {
        if pending {
            if !self.file_scan.0.is_finite() {
                self.file_scan = Stamp(now);
            }
        } else {
            self.file_scan = Stamp::default();
        }
    }

    // OLE owns mouse input during a drag. Use the shell's position sample,
    // leaving the actual mouse and all hit targets untouched.
    pub fn drag_target(&mut self, point: Option<(f32, f32)>) -> bool {
        let changed = self.drag != point;
        self.drag = point;
        changed
    }

    pub fn speech_level(&mut self, level: Option<f32>) {
        self.speech = level.map(|v| v.clamp(0., 1.));
    }
    pub fn outcome_error(&mut self, now: f64) {
        if self.awaiting {
            self.react("Sad", now);
            self.awaiting = false;
        }
    }
    fn poke(&mut self, now: f64) -> &'static str {
        let dizzy = (0.0..=1.7).contains(&(now - self.pokes[0].0));
        let word = if dizzy { "dizzy" } else { "poke" };
        self.pokes = if dizzy {
            [Stamp::default(); 2]
        } else {
            [self.pokes[1], Stamp(now)]
        };
        self.active = Some((word, now, if dizzy { 2.2 } else { 0.7 }));
        word
    }
    pub fn interact(&mut self, ui: &mut Ui, hit: &pixo_ui::Response) {
        if !self.hovered
            && hit.hovered
            && ui.st.time - self.last_hover.0 > (self.profile.cooldown() * 5.).max(1.5)
            && self
                .active
                .is_none_or(|(_, start, duration)| ui.st.time >= start + duration)
        {
            self.last_hover = Stamp(ui.st.time);
            self.react(
                if self.chat.is_some() {
                    "Curious"
                } else {
                    "Happy"
                },
                ui.st.time,
            );
        }
        self.hovered = hit.hovered;
        if hit.hovered {
            ui.cursor(pixo_ui::Cursor::Hand);
        }
        if hit.pressed {
            let word = self.poke(ui.st.time);
            self.say(word, ui.st.time);
            ui.animate();
        }
    }
    pub fn typed(&mut self, previous: usize, text: &str, now: f64) {
        let idle = now - self.last_text.0 > 2.5;
        self.last_text = Stamp(now);
        if text.len() > previous && text.ends_with(['?', '？', '؟']) {
            self.active = Some(("curious", now, 0.8));
            if self.chat.is_some()
                && !text
                    .get(..previous)
                    .unwrap_or_default()
                    .ends_with(['?', '？', '؟'])
            {
                self.say("curious", now);
            }
        } else if text.len() > previous && text.ends_with(['!', '！']) {
            self.react("Excited", now);
        } else if text.is_empty() && previous > 2 {
            self.react("On", now);
        } else if idle && previous == 0 && !text.is_empty() {
            self.react("Pick", now);
        }
    }

    fn say(&mut self, word: &'static str, now: f64) {
        if self
            .chat
            .is_some_and(|s| s.quiet || (s.professional && word != "done"))
        {
            return;
        }
        if !matches!(word, "poke" | "dizzy")
            && self
                .heard
                .is_some_and(|last| (0.0..0.65).contains(&(now - last)))
        {
            return;
        }
        self.heard = Some(now);
        if !cfg!(test) {
            pixo_sound::face(word);
        }
    }

    pub fn listening(&mut self, listening: bool, now: f64) {
        self.input_gaze = None;
        self.searching = false;
        if listening && !self.listening {
            self.react("Listen", now);
        } else if !listening && self.listening {
            // Never play a cue into the open microphone.
            self.say("listen", now);
        }
        self.listening = listening;
        self.thinking = !listening;
        self.talking = false;
    }

    pub fn conversation(&mut self, thinking: bool, talking: bool, completed: bool, now: f64) {
        if thinking && !self.awaiting {
            self.active = None;
            self.say("think", now);
        }
        if !thinking && self.awaiting && !talking && completed {
            self.react("Complete", now);
        }
        if talking && !self.talking {
            self.active = None;
        }
        self.awaiting = thinking;
        self.talking = talking;
        self.thinking = thinking;
        self.listening = false;
    }

    pub fn welcome(&mut self, ui: &mut Ui, entered: f64, typing: bool) {
        self.listening = false;
        self.talking = false;
        self.thinking = typing;
        if typing && self.active.is_some_and(|(word, _, _)| word == "wave") {
            self.active = None;
        }
        self.awaiting = false;
        if self.welcome.0 == entered {
            return;
        }
        let delay = entered + 0.26 - ui.st.time;
        if typing || self.pokes[1].0 >= entered {
            self.welcome = Stamp(entered);
        } else if delay > 0. {
            ui.wake_in(delay);
        } else {
            self.welcome = Stamp(entered);

            self.react(
                if self.chat.is_some_and(|s| s.professional) {
                    "Pick"
                } else {
                    "Wave"
                },
                ui.st.time,
            );
        }
    }

    pub fn react(&mut self, cue: &'static str, now: f64) {
        let directional = matches!(cue, "PageLeft" | "PageRight");
        let routine = directional
            || matches!(
                cue,
                "Scroll" | "Page" | "Tab" | "Pick" | "Tap" | "Press" | "Open" | "Undo" | "Unpin"
            );
        if self.profile.frequency == 0 && matches!(cue, "On" | "Copy" | "Catch") {
            return;
        }
        if routine || matches!(cue, "Anticipate" | "Message" | "LowBattery" | "Alert") {
            if self.profile.frequency == 0 {
                return;
            }
            if let Some((current, start, duration)) = self.active {
                let elapsed = now - start;
                let protected = matches!(
                    current,
                    "poke"
                        | "dizzy"
                        | "done"
                        | "wave"
                        | "love"
                        | "proud"
                        | "overload"
                        | "concerned"
                        | "satisfied"
                        | "confused"
                        | "tired"
                        | "catch"
                        | "message"
                        | "low"
                        | "wake"
                );
                if elapsed >= 0.
                    && elapsed < duration
                    && protected
                    && !matches!(cue, "Message" | "LowBattery")
                {
                    return;
                }
                if elapsed >= 0.
                    && elapsed < self.profile.cooldown().max(2.)
                    && matches!(
                        (current, cue),
                        ("message", "Message")
                            | ("low", "LowBattery")
                            | ("alert", "Alert")
                            | ("anticipate", "Anticipate")
                    )
                {
                    return;
                }
                // Coalesce wheel/tap bursts. A real direction change can retarget the glance.
                if routine
                    && !directional
                    && elapsed >= 0.
                    && (elapsed < self.profile.cooldown()
                        || elapsed < duration && matches!(current, "left" | "right" | "anticipate"))
                {
                    return;
                }
                if directional
                    && elapsed >= 0.
                    && elapsed < self.profile.cooldown()
                    && matches!(
                        (current, cue),
                        ("left", "PageLeft") | ("right", "PageRight")
                    )
                {
                    return;
                }
            }
        }
        let (word, duration) = match cue {
            "PageLeft" => ("left", 0.46),
            "PageRight" => ("right", 0.46),
            "Anticipate" => ("anticipate", 0.95),
            "Catch" => ("catch", 0.78),
            "Message" => ("message", 1.15),
            "LowBattery" => ("low", 1.7),
            "hello" => ("hello", 1.65),
            "Page" | "Tab" | "Undo" | "Pick" | "Tap" | "Press" | "Unpin" | "Open" => ("nod", 0.55),
            "On" | "Copy" => ("wink", 0.8),
            "Pin" | "Love" => ("love", 1.25),
            "Done" | "Timer" => ("proud", 1.4),
            "Nothing" | "Curious" => ("curious", 1.6),
            "Sad" => ("sad", 1.5),
            "Oops" => ("confused", 1.45),
            "Strain" => ("concerned", 2.2),
            "Cleaned" => ("satisfied", 1.4),
            "Happy" => ("happy", 1.2),
            "Complete" => ("done", 1.),
            "Wave" => ("wave", 1.8),
            "Excited" => ("excited", 1.65),
            "Tired" => ("tired", 2.2),
            "Hush" | "Pause" => ("hush", 1.1),
            "Start" | "Listen" => ("surprised", 0.75),
            "Reset" => ("blink", 0.55),
            "Snap" => ("flash", 0.9),
            "Overload" => ("overload", 2.2),
            "Eat" | "Clear" => ("gulp", 1.1),
            "Spin" => ("spin", 0.85),
            "Scroll" => ("look", 0.42),
            "Alert" => ("alert", 1.3),
            _ => return,
        };
        // Do not repeatedly restart a celebration as a batch completes.
        if matches!(word, "proud" | "satisfied" | "confused" | "concerned")
            && self.active.is_some_and(|(last, start, _)| {
                last == word
                    && (0.0..self.profile.cooldown().clamp(0.5, 2.)).contains(&(now - start))
            })
        {
            return;
        }
        // Explicit outcomes get a voice. Routine button, scroll and switch cues
        // already have UI sounds. A daily hello is scheduled by the host.
        if matches!(
            cue,
            "Wave" | "Love" | "Timer" | "Complete" | "Tired" | "Overload"
        ) {
            self.say(word, now);
        }
        self.active = Some((word, now, duration));
    }
    fn expression(&self, now: f64) -> (&'static str, f32) {
        if self.drag.is_some() {
            return ("tracking", 0.);
        }
        if let Some((word, start, duration)) = self.active {
            let u = (now - start) / duration;
            if (0.0..1.).contains(&u) {
                return (word, u as f32);
            }
        }
        if self.resting && self.profile.frequency > 0 {
            return ("sleep", 0.);
        }
        if self.file_scan.0.is_finite() {
            let start = self.file_scan.0;
            // Bound animation even if a slow drive stops replying.
            let elapsed = now - start;
            if (0.0..3.).contains(&elapsed) {
                return ("scan", (elapsed / 3.) as f32);
            }
        }
        (
            if self.talking {
                "talk"
            } else if self.listening {
                "listen"
            } else if self.thinking {
                "think"
            } else if self.hovered && self.profile.frequency > 0 {
                "smile"
            } else {
                "idle"
            },
            0.,
        )
    }
}

pub fn draw(
    ui: &mut Ui,
    th: &Theme,
    body: Rect,
    playing: bool,
    level: f32,
    hat: &str,
    state: &Reactions,
) {
    render(ui, th, body, playing, level, hat, state, None, None);
}

fn render(
    ui: &mut Ui,
    th: &Theme,
    body: Rect,
    playing: bool,
    level: f32,
    hat: &str,
    state: &Reactions,
    preview: Option<bool>,
    scene: Option<Scene>,
) {
    if body.h < 18. || body.w < 24. {
        return;
    }
    let time = ui.st.time;
    let profile = state.profile;
    let chat = state.chat.map_or(1., |s| s.intensity);
    let intensity = profile.motion() * chat;
    let strength = profile.strength() * chat;
    let cyber = profile.character == Character::Cyber || state.chat.is_some_and(|s| s.cyber);
    let (mood, u) = if strength == 0. {
        ("idle", 0.)
    } else {
        state.expression(time)
    };
    let reduced = ui.st.reduce_motion
        || intensity == 0.
        || strength == 0.
        || preview == Some(false)
        || mood == "sleep";
    let (mood, u) = match scene {
        Some(scene) if mood == "idle" && strength > 0. && profile.frequency > 0 && !playing => {
            state.page_pose(ui, scene, reduced)
        }
        _ => (mood, u),
    };
    let live = preview.is_none();
    let (phase, delay) = if state.chat.is_some() {
        chat_blink(time)
    } else {
        let phase = (time + 1.).rem_euclid(PERIOD);
        (phase, PERIOD - phase)
    };
    let open = if reduced || !live {
        1.
    } else if mood == "doze" {
        1. - (u * u * (3. - 2. * u))
    } else if mood == "wake" {
        let k = (u * 2.6).min(1.);
        k * k * (3. - 2. * k)
    } else {
        if phase < 0.2 {
            ui.animate()
        } else {
            ui.wake_in(delay)
        }
        openness(phase)
    };
    let u = if reduced
        && state
            .active
            .is_some_and(|(_, start, duration)| (0.0..duration).contains(&(time - start)))
    {
        0.5
    } else {
        u
    };
    if live && !reduced && (matches!(mood, "talk" | "listen" | "think" | "scan") || state.searching)
    {
        ui.wake_in(1. / 30.);
    }
    let a = u * std::f32::consts::TAU;
    let pulse = (a * 0.5).sin();
    if live && strength > 0. {
        if let Some((_, start, duration)) = state.active {
            let remaining = start + duration - time;
            if remaining > 0. && remaining <= duration {
                if reduced {
                    ui.wake_in(remaining);
                } else {
                    ui.animate();
                }
            }
        }
    }
    // A glance coincides with an existing blink. No new periodic wake-up.
    let glance = if !live
        || reduced
        || phase >= 0.2
        || profile.frequency == 0
        || profile.character == Character::Calm
        || ui.input.mouse_in
        || mood != "idle"
        || state.chat.is_some()
    {
        0.
    } else {
        let cycle = ((time + 1.) / PERIOD).floor() as i64;
        let spacing = if profile.frequency < 35 {
            6
        } else if profile.frequency < 80 {
            4
        } else {
            2
        };
        if cycle % spacing == 0 {
            let direction = if cycle % (spacing * 2) == 0 { 1. } else { -1. };
            direction * 0.18 * (phase as f32 * std::f32::consts::PI / 0.2).sin().powi(2)
        } else {
            0.
        }
    };
    let turning = matches!(mood, "left" | "right");
    let gaze = if reduced {
        0.
    } else if let Some((x, _)) = state.drag {
        ((x - ui.to_window(body).cx()) / 82.).clamp(-1., 1.) * 0.43
    } else if matches!(mood,"sleuth" | "reading" | "calculating") && u < 1. {
        (u * std::f32::consts::TAU).sin() * 0.29
    } else if mood == "scan" {
        (u * std::f32::consts::TAU * 2.5).sin() * 0.38
    } else if state.searching && mood == "think" {
        (time.rem_euclid(1.8) as f32 * std::f32::consts::TAU / 1.8).sin() * 0.32
    } else if let Some(x) = state.input_gaze {
        x
    } else if turning {
        // Set the new target immediately. The spring eases into the glance and
        // drops momentum in the old direction on the first reversed step.
        let release = ((1. - u) * 1.65).clamp(0., 1.);
        (if mood == "left" { -0.38 } else { 0.38 }) * release * release * (3. - 2. * release)
    } else if matches!(mood, "look" | "message") {
        0.36 * pulse
    } else if mood == "think" {
        -0.22
    } else if !live {
        0.
    } else if state.chat.is_some() && ui.input.mouse_in {
        // ui.mouse() is inverse-scaled, including the welcome zoom.
        let dx = (ui.mouse().x - body.cx()) / 44.;
        0.32 * dx / (1. + dx * dx).sqrt()
    } else if ui.input.mouse_in {
        ((ui.mouse().x - body.cx()) / 110.).clamp(-1., 1.) * 0.38
    } else {
        0.
    };
    let yaw_key = if state.chat.is_some() {
        id("chat.face.yaw")
    } else {
        id("face.yaw")
    };
    if reduced && live {
        ui.spring_snap(yaw_key, 0.);
    }
    let yaw = if !live || reduced {
        gaze
    } else if turning {
        ui.selection_with(yaw_key, gaze, 0.19)
    } else {
        ui.spring_fine(yaw_key, gaze, 0.19, 0.93) + glance
    };
    // Eyes lead, then the head catches up. Use the same mouse and idle glance
    // targets so the notch can still sleep between blinks. Keep the welcome
    // and conversation spring shared through the docking transition.
    let head_key = if state.chat.is_some() {
        id("chat.face.turn")
    } else {
        id("face.turn")
    };
    let turn = if !live {
        (gaze / 0.4).clamp(-1., 1.)
    } else if reduced {
        ui.spring_snap(head_key, 0.);
        0.
    } else if turning {
        ui.selection_with(head_key, (gaze / 0.4).clamp(-1., 1.), 0.33)
    } else {
        ui.spring_fine(head_key, (gaze / 0.4).clamp(-1., 1.), 0.33, 0.93)
            .clamp(-1., 1.)
    };
    let pitch = if !live {
        0.
    } else if let Some((_, y)) = state.drag.filter(|_| !reduced) {
        let target = ((y - ui.to_window(body).cy()) / 32.).clamp(-1., 1.);
        ui.spring_fine(id("face.pitch"), target * 1.25, 0.18, 0.95) * intensity
    } else if state.chat.is_some() && !reduced {
        let target = if state.input_gaze.is_some() {
            -0.85
        } else if ui.input.mouse_in && matches!(mood, "idle" | "smile" | "curious" | "listen") {
            let dy = (ui.mouse().y - body.cy()) / 40.;
            0.95 * dy / (1. + dy * dy).sqrt()
        } else {
            0.
        };
        ui.spring_fine(id("chat.face.pitch"), target, 0.24, 0.92) * intensity
    } else if !reduced
        && (ui.input.mouse_in || state.blend.get().releasing(time) || mood == "catch")
    {
        let dy = if ui.input.mouse_in {
            (ui.mouse().y - body.cy()) / 56.
        } else {
            0.
        };
        ui.spring_fine(
            id("face.pitch"),
            0.68 * dy / (1. + dy * dy).sqrt(),
            0.19,
            0.93,
        ) * intensity
    } else {
        if live {
            ui.spring_snap(id("face.pitch"), 0.);
        }
        0.
    };
    let yaw = if !reduced && mood == "think" {
        yaw + 0.09 * (time as f32 * 2.8).sin()
    } else {
        yaw
    };
    let beat = if playing && !reduced && live {
        ui.spring_with(id("face.beat"), level.clamp(0., 1.), 0.22, 0.85) * intensity
    } else {
        if live {
            ui.spring_snap(id("face.beat"), 0.);
        }
        0.
    };
    let bounce = if reduced {
        0.
    } else {
        match mood {
            "nod" => -pulse * (1. - u) * 1.6,
            "catch" => -(a * 1.35).sin() * (1. - u).powi(2) * 2.3,
            "doze" => -u * 0.8,
            "wake" => 0.88 * pulse,
            "anticipate" => 0.68 * pulse,
            "message" | "inbox" | "ready" => pulse * 0.85,
            "working" | "locked-in" => (a * 1.5).sin() * pulse * 0.65,
            "gulp" => -pulse,
            "hello" | "happy" | "done" | "wave" => {
                1.6 * ((u * 2.25).min(1.) * std::f32::consts::PI).sin().powi(2)
            }
            "alert" | "surprised" => 2.3 * ((u * 2.7).min(1.) * std::f32::consts::PI).sin().powi(2),
            "love" => pulse,
            "excited" => 1.7 * (a * 1.5).sin().powi(2),
            "poke" | "dizzy" => -(a * 1.6).sin() * (1. - u),
            _ => 0.,
        }
    };
    let breath = if state.chat.is_some() && body.w >= 100. && !reduced {
        // Reuse the welcome orbit cadence. No new wake-ups while idle.
        let cycle = time.rem_euclid(4.6) as f32 * std::f32::consts::TAU / 4.6;
        0.36 * (cycle + 0.18 * cycle.sin()).sin()
    } else {
        0.
    };
    // Reuse existing blink, orbit and speech frames. No free-running idle
    // oscillator on the small face. Keep turns clear of adjacent text.
    let speech = if !reduced && matches!(mood, "talk" | "listen") {
        state.speech.unwrap_or_else(|| {
            let phase = time.rem_euclid(1.2) as f32 * std::f32::consts::TAU / 1.2;
            0.5 + 0.5 * phase.sin()
        })
    } else {
        0.
    };
    let lean = (turn + 0.45 * glance) * intensity;
    let drift = 0.84 * lean + 0.42 * breath * intensity;
    let dip = 0.43 * pitch + (0.34 * (1. - open) - 0.44 * speech) * intensity;
    let top = if hat == "none" { 8. } else { 13. };
    let fit = (body.h / (top + 9.)).min(1.);
    let min_y = body.y + top * fit;
    let max_y = (body.bottom() - 9. * fit).max(min_y);
    let y = body.cy() + 0.9 - beat * 1.6 - (1.3 * bounce + breath) * intensity + dip;
    let center = pt(body.cx() + drift * fit, y.clamp(min_y, max_y));
    let squeeze = if !reduced && mood == "catch" {
        (a * 1.5).sin() * (1. - u).powi(2) * 0.84
    } else if !reduced && matches!(mood, "happy" | "proud" | "excited" | "wake") {
        (a * 1.6).sin() * (1. - u) * 0.28
    } else if !reduced && mood == "gulp" {
        (a * 2.55).sin() * (1. - u).powi(2) * 1.15
    } else if !reduced && matches!(mood, "nod" | "blink" | "flash") {
        (a * 1.3).sin() * (1. - u) * 0.46
    } else if !reduced && matches!(mood, "poke" | "dizzy") {
        let seconds = u * if mood == "poke" { 0.7 } else { 2.2 };
        if seconds < 0.37 {
            (seconds * 21.).sin() * (1. - seconds / 0.37)
        } else {
            0.
        }
    } else {
        0.
    };
    let tilt = if reduced {
        0.
    } else {
        match mood {
            "hello" => (a * 2.).sin() * 13. * pulse,
            "wave" => (a * 1.5).sin() * 6. * pulse,
            "done" | "happy" => -4. * pulse,
            "talk" => 2.5 * speech,
            "dizzy" | "overload" => (a * 3.).sin() * 12. * pulse,
            "wink" => 8. * pulse,
            "proud" => -9. * pulse,
            "listen" => 5. * (time as f32 * 3.).sin(),
            "idle" if playing => beat * 6.,
            "spin" if intensity >= 0.8 => 360. * u * u * (3. - 2. * u),
            "spin" => (a * 1.5).sin() * 14. * pulse,
            "brr" => (a * 3.).sin() * 5. * pulse,
            "cozy" | "peaceful" | "content" => -6. * pulse,
            "sleuth" | "inbox" | "attentive" | "raincoat" => 8. * pulse,
            "curious" => 11. * pulse,
            "sad" => -11. * pulse,
            "confused" => 12. * pulse,
            "concerned" => -5. * pulse,
            "satisfied" => -4. * (a * 1.5).sin() * pulse,
            "scan" => yaw * 13.,
            "message" => -4. * pulse,
            "low" => -6. * pulse,
            "poke" => squeeze * 10.,
            _ => 0.,
        }
    };
    let shrink = if !reduced && matches!(mood, "tired" | "low" | "sad" | "hush") {
        0.1 * pulse
    } else {
        0.
    };
    let squeeze = squeeze * intensity;
    let shrink = shrink * intensity;
    // Let a deliberate expression lead rather than stacking two large tilts.
    let roll = if mood == "spin" && !reduced && intensity >= 0.8 {
        tilt
    } else {
        tilt * intensity + lean * (6. - tilt.abs()).max(0.)
    };
    ui.cv.push_rotate(roll, center);
    ui.cv.push_scale(
        fit * (1. + 0.21 * squeeze + breath * intensity * 0.025 - 0.044 * lean * lean),
        fit * (1. - 0.27 * squeeze - shrink + breath * intensity * 0.036),
        center,
    );
    let neon = th.is_neon();
    let (a, b, ink) = if neon {
        (rgb(0x141c27), rgb(0x05080c), th.accent)
    } else {
        (
            rgb(0xf6f6f8).mix(th.accent, 0.05),
            rgb(0xc2c4cc).mix(th.accent, 0.12),
            match th.key {
                "coffee" => rgb(0x38231b),
                "crystal" => rgb(0x162442),
                "abyss" => rgb(0x0c3239),
                "g6" => rgb(0x31162b),
                _ => rgb(0x161922),
            },
        )
    };
    let fill = Paint::linear(pt(0.85, 0.05), pt(0.15, 0.95), &[stop(0., a), stop(1., b)]);
    if neon {
        ui.cv.stroke_path(
            silhouette(),
            center,
            1.,
            th.accent.a(0.28),
            &Stroke::round(3.),
        );
    }
    ui.cv.fill_path(silhouette(), center, 1., &fill);
    if neon {
        ui.cv
            .stroke_path(silhouette(), center, 1., th.accent, &Stroke::round(1.));
    }
    let animation = if reduced { 0. } else { intensity };
    accessories::hat(ui, center, th.accent, hat, mood, u, yaw, turn, animation);
    if cyber {
        let offset = if reduced { 0. } else { 0.5 * intensity * pulse };
        for side in [-1., 1.] {
            let x = center.x + side * (8.3 + offset);
            let tint = if side < 0. {
                rgb(0x25e8ff)
            } else {
                rgb(0xff418a)
            };
            ui.cv.line(
                pt(x, center.y - 0.5),
                pt(x, center.y + 2.1),
                tint,
                &Stroke::round(0.85),
            );
        }
    }
    let level = if reduced {
        None
    } else {
        state.speech.map(|n| n * intensity)
    };
    let features = pt(center.x, center.y + pitch);
    let mut blend = state.blend.get();
    let old = blend.advance(time, mood, u, reduced || !live);
    state.blend.set(blend);
    let gesture = animation * strength.sqrt();
    let mut opacity = 1.;
    if let Some((prior, old_u, k)) = old {
        // Direct2D multiplies the ink alpha, without allocating a second surface.
        ui.cv.push_alpha(1. - k);
        expression::paint(
            ui,
            th,
            features,
            ink,
            prior,
            old_u,
            open,
            yaw * intensity,
            playing,
            beat,
            level,
            !reduced,
            strength,
            cyber,
        );
        if !(prior == "tracking" && mood == "catch") {
            accessories::hands(ui, th, center, body, prior, old_u, yaw, pitch, gesture);
        }
        ui.cv.pop();
        opacity = k;
        ui.cv.push_alpha(k);
        ui.animate();
    }
    expression::paint(
        ui,
        th,
        features,
        ink,
        mood,
        u,
        open,
        yaw * intensity,
        playing,
        beat,
        level,
        !reduced,
        strength,
        cyber,
    );
    if old.is_some() {
        ui.cv.pop();
    }
    if let Some(scene) = scene.filter(|_| strength > 0. && profile.frequency > 0 && mood != "sleep") {
        header::detail(ui, th, center, scene, pulse * animation);
    }
    let hands = if mood == "tracking" {
        gesture * opacity
    } else {
        gesture
    };
    accessories::hands(ui, th, center, body, mood, u, yaw, pitch, hands);
    ui.cv.pop();
    ui.cv.pop();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_profile_clamps_motion_and_keeps_errors_distinct_from_success() {
        let mut f = Reactions::default();
        let mut s = pixo_core::settings::Settings::default();
        s.ai_personality = "professional".into();
        s.ai_expression = -1;
        f.configure_chat(&s);
        assert_eq!(f.chat.unwrap().intensity, 0.);
        f.conversation(true, false, false, 1.);
        assert!(f.heard.is_none());
        f.outcome_error(2.);
        f.conversation(false, false, true, 2.);
        assert_eq!(f.expression(2.1).0, "sad");
        f.outcome_error(4.);
        assert_eq!(f.expression(4.).0, "idle");
        s.ai_face_sounds = false;
        s.ai_personality = "cyber".into();
        s.ai_expression = 150;
        f.configure_chat(&s);
        assert_eq!(f.chat.unwrap().intensity, 1.);
        f.react("Wave", 5.);
        assert!(f.heard.is_none());
        f.track_input(100, false);
        assert_eq!(f.input_gaze, Some(0.34));
        f.listening(true, 6.);
        assert!(f.input_gaze.is_none());
    }

    #[test]
    fn event_faces_are_bounded_and_never_speak_over_action_sounds() {
        let mut face = Reactions::default();
        for (cue, expected) in [
            ("Done", "proud"),
            ("Strain", "concerned"),
            ("Cleaned", "satisfied"),
            ("Oops", "confused"),
        ] {
            face.react(cue, 1.);
            face.react("Scroll", 1.1);
            assert_eq!(face.expression(1.2).0, expected);
            assert_eq!(face.expression(4.).0, "idle");
            assert!(face.heard.is_none());
        }
        face.file_search(true, 5.);
        assert_eq!(face.expression(5.1).0, "scan");
        assert!(face.drag_target(Some((100., 23.))));
        assert!(!face.drag_target(Some((100., 23.))));
        assert_eq!(face.expression(5.2).0, "tracking");
        face.drag_target(None);
        face.file_search(true, 7.);
        assert_eq!(face.expression(8.1).0, "idle");
        face.file_search(false, 9.);
        face.file_search(true, 10.);
        assert_eq!(face.expression(10.2).0, "scan");
        face.file_search(false, 10.3);
        assert_eq!(face.expression(10.3).0, "idle");
    }

    #[test]
    fn wheel_does_not_replace_completion_while_speaking() {
        let mut face = Reactions::default();
        face.typed(2, "Hi!", 0.);
        assert_eq!(face.expression(0.).0, "excited");
        face.react("Complete", 1.);
        face.react("Scroll", 1.1);
        assert_eq!(face.expression(1.2).0, "done");
        face.react("Scroll", 2.1);
        assert_eq!(face.expression(2.2).0, "look");
    }

    #[test]
    fn speech_is_triggered_by_transitions_not_frame_count() {
        let mut face = Reactions::default();
        face.react("Excited", -2.);
        assert!(face.heard.is_none());
        face.conversation(true, false, false, 1.);
        assert_eq!(face.heard, Some(1.));
        face.conversation(true, false, false, 2.);
        assert_eq!(face.heard, Some(1.));
        face.conversation(false, false, false, 3.);
        assert_eq!(face.heard, Some(1.));
        assert_eq!(face.expression(3.).0, "idle");
        face.conversation(true, false, false, 4.);
        face.conversation(false, false, true, 5.);
        assert_eq!(face.heard, Some(5.));
        assert_eq!(face.expression(5.).0, "done");
        face.conversation(false, true, false, 6.5);
        assert_eq!(face.expression(6.5).0, "talk");
        face.listening(true, 7.);
        assert_eq!(face.expression(8.).0, "listen");
        assert_eq!(face.heard, Some(5.));
        face.listening(false, 8.);
        face.listening(false, 9.);
        assert_eq!(face.heard, Some(8.));
    }

    #[test]
    fn rendered_emotions_are_distinct_and_motion_reduction_is_still() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(128, 96, 1.).unwrap();
        let th = Theme::for_key("mono", 12);
        let render = |cue: &'static str, time: f64, reduced: bool| {
            let mut state = pixo_ui::UiState::default();
            let mut input = pixo_ui::Input::default();
            let mut face = Reactions::default();
            face.react(cue, 0.);
            state.reduce_motion = reduced;
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, time);
            ui.push_zoom(3., pt(64., 48.));
            draw(
                &mut ui,
                &th,
                rect(43., 36., 42., 24.),
                false,
                0.,
                "none",
                &face,
            );
            ui.pop();
            surface.end(&gfx, ui.end()).unwrap();
            (
                surface.pixels(&gfx).unwrap(),
                state.animating,
                state.wake_at,
            )
        };
        let (idle, animating, wake) = render("", 0.5, false);
        assert!(!animating && wake.is_some_and(|w| w > 1.));
        assert_ne!(idle, render("Love", 0.5, false).0);
        for cue in ["Cleaned", "Strain", "Done", "Oops"] {
            assert_ne!(idle, render(cue, 0.5, false).0);
            assert_eq!(render(cue, 0.3, true).0, render(cue, 0.6, true).0);
        }
        assert_ne!(render("Wave", 0.44, false).0, render("Wave", 0.67, false).0);
        assert_eq!(render("Wave", 0.44, true).0, render("Wave", 0.67, true).0);
    }

    #[test]
    fn head_turn_moves_the_silhouette_and_settles_in_both_sizes() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(128, 120, 1.).unwrap();
        let th = Theme::for_key("neon", 12);
        for chat in [false, true] {
            let mut face = Reactions::default();
            if chat {
                let mut settings = pixo_core::settings::Settings::default();
                settings.ai_expression = 100;
                face.configure_chat(&settings);
            }
            let render = |right: bool, reduced: bool, hat: &str| {
                let mut state = pixo_ui::UiState::default();
                state.reduce_motion = reduced;
                let mut input = pixo_ui::Input::default();
                input.mouse_in = true;
                input.mouse = pt(if right { 480. } else { -352. }, 60.);
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 0.5);
                ui.push_zoom(4., pt(64., 60.));
                let slot = if chat {
                    rect(9., 37., 110., 46.)
                } else {
                    rect(52., 51., 24., 18.)
                };
                draw(&mut ui, &th, slot, false, 0., hat, &face);
                ui.pop();
                surface.end(&gfx, ui.end()).unwrap();
                assert!(!state.animating, "a stationary glance should sleep");
                let mut area = 0.;
                let mut sum = 0.;
                for (i, p) in surface.pixels(&gfx).unwrap().chunks_exact(4).enumerate() {
                    let alpha = p[3] as f32;
                    sum += (i % 128) as f32 * alpha;
                    area += alpha;
                    if !chat && alpha > 35. {
                        assert!((24..96).contains(&(i / 128)), "{hat} or chin clipped");
                        assert!((16..112).contains(&(i % 128)), "{hat} out of bounds");
                    }
                }
                sum / area
            };
            // Opaque eyes move within the face. Alpha changes only when the
            // entire silhouette moves, independently of its expression.
            for hat in ["none", "witch", "party", "santa", "crown", "cap", "beanie", "gaming"] {
                let shift = render(true, false, hat) - render(false, false, hat);
                assert!(
                    (2.0..10.0).contains(&shift),
                    "unexpected {hat} shift {shift}"
                );
                assert_eq!(render(true, true, hat), render(false, true, hat));
            }
        }
    }

    #[test]
    fn pokes_use_the_original_rolling_window_and_recover() {
        let mut s = Reactions::default();
        for (when, cue) in [(0., "poke"), (1., "poke"), (2., "poke"), (2.5, "dizzy")] {
            assert_eq!(s.poke(when), cue);
        }
        assert_eq!(s.expression(4.6).0, "dizzy");
        assert_eq!(s.expression(4.71).0, "idle");
        assert_eq!(s.poke(4.72), "poke");
        s.react("Copy", 5.);
        assert_eq!(s.expression(5.5).0, "wink");
    }

    #[test]
    fn typing_reacts_to_meaningful_transitions_only() {
        let mut face = Reactions::default();
        face.typed(0, "H", 0.);
        face.typed(1, "He", 0.25);
        assert_eq!(face.expression(0.6).0, "idle");
        face.typed(2, "How?", 1.);
        assert_eq!(face.expression(1.1).0, "curious");
        face.typed(4, "", 1.2);
        assert_eq!(face.expression(1.3).0, "wink");
    }
    #[test]
    fn hit_area_excludes_the_clock_and_battery() {
        for gap in [0., 8.] {
            let r = rect(255., gap, 150., 26.);
            let hit = bounds(r);
            assert!(hit.contains(r.center()));
            for dx in [-45., -14., 14., 45.] {
                assert!(!hit.contains(pt(r.cx() + dx, r.cy())));
            }
            assert!(!hit.contains(pt(r.cx(), gap)));
        }
    }

    #[test]
    fn chat_blinks_keep_their_irregular_gaps() {
        for t in [3.2, 8.9, 9.25, 13.1, 16.65, 23.] {
            let (phase, wake) = chat_blink(t + 0.07);
            assert!((openness(phase) - 0.06).abs() < 0.001);
            assert!(wake > 0.2);
        }
        assert_eq!(openness(chat_blink(3.2 + PERIOD + 0.07).0), 1.);
    }

    #[test]
    fn silent_gestures_preserve_direction_and_completion() {
        let mut face = Reactions::default();
        face.react("PageLeft", 1.);
        face.react("PageLeft", 1.05);
        face.react("Scroll", 1.08);
        assert_eq!(face.expression(1.1).0, "left");
        assert!(face.expression(1.1).1 > 0.2);
        face.react("PageRight", 1.13);
        assert_eq!(face.expression(1.14).0, "right");
        face.react("Anticipate", 1.2);
        assert_eq!(face.expression(1.24).0, "anticipate");
        face.react("Done", 1.3);
        face.react("PageLeft", 1.35);
        assert_eq!(face.expression(1.4).0, "proud");
        face.react("Message", 1.5);
        assert_eq!(face.expression(1.6).0, "message");
        face.react("LowBattery", 1.8);
        assert_eq!(face.expression(1.9).0, "low");
        face.drag_target(Some((34., 1.)));
        assert_eq!(face.expression(2.).0, "tracking");
        face.drag_target(None);
        face.react("Catch", 2.1);
        assert_eq!(face.expression(2.2).0, "catch");
        assert!(face.heard.is_none());
        face.profile.frequency = 0;
        face.react("PageLeft", 4.);
        assert_eq!(face.expression(4.1).0, "idle");
    }

    #[test]
    fn page_glance_follows_the_first_reversed_frame() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(160, 120, 1.).unwrap();
        let th = Theme::for_key("mono", 15);
        for direction in [-1., 1.] {
            let mut st = pixo_ui::UiState::default();
            let mut input = pixo_ui::Input::default();
            let mut face = Reactions::default();
            let mut previous = 0.;
            for frame in 0..=4 {
                if frame == 1 || frame == 4 {
                    face.react(
                        if (frame == 1) == (direction > 0.) {
                            "PageRight"
                        } else {
                            "PageLeft"
                        },
                        frame as f64 / 60.,
                    );
                }
                let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, frame as f64 / 60.);
                let center = pt(80., 60.);
                ui.push_zoom(6., center);
                draw(
                    &mut ui,
                    &th,
                    Rect::centered(center, 42., 24.),
                    false,
                    0.,
                    "none",
                    &face,
                );
                ui.pop();
                off.end(&g, ui.end()).unwrap();
                input.end_frame();
                let mut mass = 0.;
                let mut moment = 0.;
                for (i, p) in off.pixels(&g).unwrap().chunks_exact(4).enumerate() {
                    let a = p[3] as f32;
                    mass += a;
                    moment += a * (i % 160) as f32;
                }
                let pos = moment / mass;
                if frame == 3 {
                    assert!((pos - previous) * direction > 0.);
                }
                if frame == 4 {
                    assert!((pos - previous) * direction < 0.);
                }
                previous = pos;
            }
        }
    }

    #[test]
    fn sleeping_face_and_stationary_preview_request_no_frames() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(80, 44, 1.).unwrap();
        let th = Theme::for_key("neon", 15);
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        let mut face = Reactions::default();
        let body = rect(19., 10., 42., 24.);
        assert!(face.set_resting(true, 1.));
        assert_eq!(face.expression(1.2).0, "doze");
        assert!(!face.set_resting(true, 1.4));
        assert_eq!(face.expression(2.).0, "sleep");
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, 3.7);
        draw(&mut ui, &th, body, false, 0., "witch", &face);
        off.end(&g, ui.end()).unwrap();
        assert!(!st.animating && st.wake_at.is_none());
        assert!(face.set_resting(false, 4.));
        assert_eq!(face.expression(4.1).0, "wake");
        assert_eq!(face.expression(5.).0, "idle");
        assert!(face.heard.is_none());
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, 8.4);
        let settings = pixo_core::settings::Settings::default();
        for style in ["companion", "calm", "playful", "cyber"] {
            preview(&mut ui, &th, body, &settings, style, None);
        }
        off.end(&g, ui.end()).unwrap();
        assert!(!st.animating && st.wake_at.is_none());
    }
    #[test]
    fn returning_during_a_doze_releases_the_pose() {
        let mut face = Reactions::default();
        face.set_resting(true, 1.);
        face.set_resting(false, 1.4);
        assert_eq!(face.expression(1.6).0, "wake");
        assert_eq!(face.expression(2.2).0, "idle");
        face.react("Message", 2.4);
        face.set_resting(true, 2.5);
        face.set_resting(false, 2.8);
        assert_eq!(face.expression(2.9).0, "message");
    }

    #[test]
    fn blink_has_continuous_close_and_recovery() {
        assert_eq!(openness(0.), 1.);
        assert_eq!(openness(0.07), 0.06);
        assert_eq!(openness(0.2), 1.);
        for hz in [60, 120, 144, 240] {
            let mut prev = 1.;
            for frame in 1..=hz / 4 {
                let value = openness(frame as f64 / hz as f64);
                assert!((value - prev).abs() < 0.35);
                assert!((0.06..=1.).contains(&value));
                prev = value;
            }
            assert_eq!(prev, 1.);
        }
    }
}
