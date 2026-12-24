mod local;
use super::*;
use std::sync::atomic::AtomicU8;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::{
    Foundation::WAIT_TIMEOUT,
    Media::Speech::*,
    System::{Com::*, Threading::WaitForSingleObject},
};

#[derive(Default)]
pub(super) struct Voice {
    job: Option<Job>,
    speech: Option<Arc<AtomicBool>>,
    mouth: Option<Arc<AtomicU8>>,
    pub dictated: bool,
    pub spoken_turn: bool,
    consent: Option<String>,
}
struct Job {
    cancel: Arc<AtomicBool>,
    finish: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    peak: Arc<AtomicU8>,
    result: Receiver<Result<Option<String>, String>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Drop for Voice {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Voice {
    pub fn stop(&mut self) {
        self.job = None;
        self.mouth = None;
        self.consent = None;
        if let Some(s) = self.speech.take() {
            s.store(true, Ordering::Release);
        }
    }
    pub(super) fn mouth_level(&self) -> Option<f32> {
        match self.mouth.as_ref()?.load(Ordering::Relaxed) {
            255 => None, // Voice did not supply mouth shapes.
            value => Some(value as f32 / 100.),
        }
    }
    pub fn speaking(&self) -> bool {
        self.speech
            .as_ref()
            .is_some_and(|s| !s.load(Ordering::Acquire))
    }
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.consent.is_some()
    }
    pub fn speak(&mut self, text: String, rate: f64, voice_id: String, wake: Wake) {
        self.stop();
        let flag = Arc::new(AtomicBool::new(false));
        self.speech = Some(flag.clone());
        let mouth = Arc::new(AtomicU8::new(255));
        self.mouth = Some(mouth.clone());
        std::thread::spawn(move || {
            unsafe {
                let init = CoInitializeEx(None, COINIT_MULTITHREADED);
                if let Ok(v) = CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_INPROC_SERVER)
                {
                    crate::speech::select(&v, &voice_id);
                    let text = pixo_docs::spoken_text(&text);
                    let _ = v.SetRate((rate.clamp(0.5, 2.).log2() * 6.).round() as i32);
                    let text = HSTRING::from(text);
                    if v.Speak(&text, (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32, None)
                        .is_ok()
                    {
                        let event = v.SpeakCompleteEvent();
                        // Sample at the existing cancellation cadence. Some voices
                        // never report visemes, so keep the animation fallback.
                        let mut seen_viseme = false;
                        while WaitForSingleObject(event, 65) == WAIT_TIMEOUT {
                            let mut status = SPVOICESTATUS::default();
                            if v.GetStatus(&mut status, std::ptr::null_mut()).is_ok() {
                                let shape = status.VisemeId.0;
                                seen_viseme |= shape != 0;
                                if seen_viseme {
                                    mouth.store(match shape {
                                        0 | 21 => 0,
                                        1..=4 | 9 | 11 => 100,
                                        5..=10 | 12..=14 => 65,
                                        _ => 28,
                                    }, Ordering::Relaxed);
                                }
                            }
                            if flag.load(Ordering::Acquire) {
                                let _ =
                                    v.Speak(PCWSTR::null(), SPF_PURGEBEFORESPEAK.0 as u32, None);
                                break;
                            }
                        }
                    }
                }
                if init.is_ok() {
                    CoUninitialize();
                }
            }
            flag.store(true, Ordering::Release);
            wake();
        });
    }
}

impl ChatPanel {
    pub fn stop_voice(&mut self) {
        self.voice.stop();
    }
    pub(super) fn read_reply(&mut self, cx: &Cx) {
        if self.voice.speaking() {
            self.voice.stop();
            return;
        }
        if let (Some(w), Some(text)) = (self.wake.clone(), self.last_answer().map(str::to_owned)) {
            self.voice.speak(text, cx.settings.ai_voice_rate, cx.settings.ai_voice_id.clone(), w);
        }
    }
    pub(super) fn begin_voice(&mut self, cx: &Cx, confirmed: bool) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let s = &cx.settings;
        if !s.ai_voice || self.pending.is_some() {
            return;
        }
        let cloud = matches!(s.ai_voice_engine.as_str(), "ai" | "openrouter");
        let accurate = s.ai_voice_model == "accurate";
        let setup = if cloud {
            None
        } else {
            local::needs_setup(accurate)
        };
        if !confirmed {
            if let Some(mb) = setup {
                self.voice.consent = Some(format!("{} · {mb} MB", t("Download offline speech?")));
                return;
            }
            if cloud {
                self.voice.consent = Some(t(
                    "Record and send audio to your AI provider for transcription?",
                ));
                return;
            }
        }
        let lang = s.ai_voice_language.clone();
        let provider = s.ai_provider.clone();
        let model = if provider == "gemini" {
            s.ai_gemini_model.clone()
        } else {
            s.ai_model.clone()
        };
        self.voice.stop();
        if !self.reviewing_message() { self.local = None; }
        self.error.clear();
        self.dock.sheet = Sheet::None;
        let cancel = Arc::new(AtomicBool::new(false));
        let finish = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(if setup.is_some() { 0 } else { 1 }));
        let (tx, rx) = mpsc::channel();
        let peak = Arc::new(AtomicU8::new(0));
        self.voice.job = Some(Job {
            peak: peak.clone(),
            cancel: cancel.clone(),
            finish: finish.clone(),
            state: state.clone(),
            result: rx,
        });
        std::thread::spawn(move || {
            let run = || -> Result<Option<String>, String> {
                if setup.is_some() {
                    local::setup(accurate, &cancel)?;
                    return Ok(None);
                }
                if cloud {
                    keys::choose(&provider);
                    if !keys::has_key() {
                        return Err("Add an AI key in Settings".into());
                    }
                }
                let wav = pixo_audio::mic::dictate_metered(&finish, &cancel, |amplitude| {
                    peak.fetch_max((amplitude * 255.) as u8, Ordering::Relaxed);
                })?;
                state.store(2, Ordering::Release);
                wake();
                if cancel.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let text = if cloud {
                    let model =
                        openrouter::audio_model(&model).ok_or("No audio model available")?;
                    openrouter::transcribe(&model, &wav, &cancel)?
                } else {
                    local::transcribe(wav, accurate, &lang, &cancel)?
                };
                Ok(Some(text))
            };
            let _ = tx.send(run());
            wake();
        });
    }
    pub(super) fn voice_button(&mut self, ui: &mut Ui, cx: &mut Cx, b: Rect) {
        if !cx.settings.ai_voice {
            self.voice.stop();
            return;
        }
        let label = if self.voice.job.is_some() {
            "Stop recording or cancel"
        } else {
            "Dictate · Ctrl+M"
        };
        let mic = pixo_kit::circle_button(
            ui,
            cx.th,
            id("chat.mic"),
            b,
            if self.voice.job.is_some() {
                "\u{E71A}"
            } else {
                "\u{E720}"
            },
            14.,
        );
        ui.tip(&mic, b, &t(label));
        if mic.clicked || cx.current && ui.take_key(77, true, false) {
            if let Some(job) = &self.voice.job {
                if job.state.load(Ordering::Acquire) == 1 {
                    job.finish.store(true, Ordering::Release);
                } else {
                    self.voice.stop();
                }
            } else {
                self.begin_voice(cx, false);
            }
            ui.animate();
        }
    }
    pub(super) fn voice_view(&mut self, ui: &mut Ui, cx: &mut Cx, b: Rect) -> bool {
        let th = cx.th;
        if let Some(msg) = &self.voice.consent {
            ui.cv.text(
                msg,
                rect(b.x, b.y, b.w, b.h - 39.),
                &th.text(12.).center().middle().wrap(),
            );
            if capsule(
                ui,
                th,
                id("chat.allow"),
                rect(b.cx() - 105., b.bottom() - 34., 100., 28.),
                &t("Continue"),
                Tone::Accent,
            )
            .clicked
            {
                self.voice.consent = None;
                self.begin_voice(cx, true);
            }
        } else if let Some(job) = &self.voice.job {
            let state = job.state.load(Ordering::Acquire);
            let label = match state {
                0 => "Setting up offline speech…",
                1 => "Listening…",
                _ => "Transcribing…",
            };
            if cx.settings.notch_face && b.h >= 93. {
                self.face.configure_chat(cx.settings);
                self.face.listening(state == 1, ui.st.time);
                let level = job.peak.swap(0, Ordering::Relaxed) as f32 / 255.;
                self.face.speech_level((state == 1).then_some(level.sqrt()));
                let now = pixo_core::time::local_now();
                let hat = crate::outfit::current(&cx.settings.face_outfit, now.month, now.day);
                let area = rect(b.cx() - 21., b.y + (b.h - 39.) * 0.5 - 28., 42., 30.);
                crate::face::draw(ui, th, area, false, 0., hat, &self.face);
            }
            ui.cv.text(
                &t(label),
                rect(
                    b.x,
                    b.y + if cx.settings.notch_face && b.h >= 93. {
                        28.
                    } else {
                        0.
                    },
                    b.w,
                    b.h - 39.
                        - if cx.settings.notch_face && b.h >= 93. {
                            28.
                        } else {
                            0.
                        },
                ),
                &th.text(14.).center().middle(),
            );
            if state == 1
                && capsule(
                    ui,
                    th,
                    id("chat.finish"),
                    rect(b.cx() - 105., b.bottom() - 34., 100., 28.),
                    &t("Finish"),
                    Tone::Accent,
                )
                .clicked
            {
                job.finish.store(true, Ordering::Release);
            }
            match job.result.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                result => {
                    self.voice.job = None;
                    match result {
                        Ok(Ok(Some(words))) => {
                            if !self.prompt.is_empty() {
                                self.prompt.push(' ');
                            }
                            self.prompt.push_str(words.trim());
                            self.voice.dictated = true;
                            ui.edit_state(id("chat.prompt")).to_end(&self.prompt);
                            ui.set_focus(id("chat.prompt"));
                            if cx.settings.ai_voice_send && !cx.settings.ai_voice_double_check {
                                self.submit_prompt(ui, cx);
                            }
                        }
                        Ok(Ok(None)) => {
                            self.local = Some(Local {
                                text: t("Offline speech is ready. Press Ctrl+M to record."),
                                ..Default::default()
                            })
                        }
                        Ok(Err(error)) => self.error = error,
                        _ => self.error = t("Speech stopped"),
                    }
                    ui.animate();
                    return true;
                }
            }
        } else {
            return false;
        }
        if capsule(
            ui,
            th,
            id("chat.cancel_voice"),
            rect(b.cx() + 5., b.bottom() - 34., 100., 28.),
            &t("Cancel"),
            Tone::Plain,
        )
        .clicked
        {
            self.voice.stop();
            ui.animate();
        }
        true
    }
}
