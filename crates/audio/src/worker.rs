//! The audio thread: owns every Core Audio object, applies the queued writes, and turns Windows'
//! notifications into the snapshot. It sleeps on its queue; nothing here runs on a timer of its own
//! (the two deadlines below are one-shots: "read the device lists once the burst of changes is over").

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{implement, Interface, Ref, BOOL, GUID, PCWSTR};
use windows::Win32::Foundation::{PROPERTYKEY, S_OK};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eMultimedia, eRender, AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive, AudioSessionStateExpired, EDataFlow, ERole,
    IAudioSessionControl, IAudioSessionControl2, IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2, IAudioSessionNotification, IAudioSessionNotification_Impl,
    IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, ISimpleAudioVolume, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::GetCurrentProcessId;

use crate::audio::{overlay, App, Device, State};
use crate::com::{app_path, describe, file_description, file_name, indirect, lock, take, Com, Free};

type Win<T> = windows::core::Result<T>;

/// Marks the changes we make ourselves: Windows hands it back with each notification, and ours are
/// skipped. (Without it a slider being dragged is pulled back by the echo of its own earlier value.)
const OURS: GUID = GUID::from_u128(0x7069786f_2d61_7564_696f_2d7069786f33);

/// How long the device lists wait after a change: a headset unplugged sends 6-10 notifications at once.
const QUIET: Duration = Duration::from_millis(400);

pub(crate) enum Msg {
    // from the app
    Writes,
    Quiet(Option<(String, u8)>),
    AppMicMute(String, bool, Sender<bool>),
    SetDefault(String),
    Scan,
    Reinit,
    Heal,
    Stop,
    // from Windows (its own threads)
    EndpointVolume { mic: bool, gen: u32, volume: f32, muted: bool },
    DefaultChanged { mic: bool },
    Devices,
    SessionNew(u64, Free<IAudioSessionControl>),
    SessionVolume(u64, f32, bool),
    SessionState(u64, AudioSessionState),
    SessionMeta(u64),
    SessionGone(u64),
}

pub(crate) fn spawn(st: Arc<State>, tx: Sender<Msg>, rx: Receiver<Msg>) -> Option<JoinHandle<()>> {
    let run = move || {
        let _com = Com::init();
        Worker {
            st,
            tx,
            rx,
            en: None,
            client: None,
            out: None,
            mic: None,
            gens: [0; 2],
            eps: vec![],
            ids: 0,
            own_pid: unsafe { GetCurrentProcessId() },
            names: HashMap::new(),
            mic_muted: vec![],
            quiet: None,
            scan_at: None,
            scan_tries: 0,
            heal_at: None,
            healed: None,
            dirty: false,
            sessions_dirty: false,
        }
        .run(); // (dropped here, before COM closes)
    };
    match std::thread::Builder::new().name("pixo-audio".into()).spawn(run) {
        Ok(t) => Some(t),
        Err(e) => {
            pixo_core::log!("audio: no thread: {e}");
            None
        }
    }
}

// what Windows calls -------------------------------------------------------------------------------
// (on its own threads: each only posts a message; none calls back into Core Audio, which can deadlock)

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCb {
    tx: Sender<Msg>,
    mic: bool,
    gen: u32,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCb_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Win<()> {
        if let Some(d) = unsafe { data.as_ref() } {
            if d.guidEventContext != OURS {
                let _ = self.tx.send(Msg::EndpointVolume { mic: self.mic, gen: self.gen, volume: d.fMasterVolume, muted: d.bMuted.as_bool() });
            }
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceCb {
    tx: Sender<Msg>,
}

impl IMMNotificationClient_Impl for DeviceCb_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Win<()> {
        let _ = self.tx.send(Msg::Devices);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Win<()> {
        let _ = self.tx.send(Msg::Devices);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Win<()> {
        let _ = self.tx.send(Msg::Devices);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Win<()> {
        if flow == eRender && role == eMultimedia {
            let _ = self.tx.send(Msg::DefaultChanged { mic: false });
        } else if flow == eCapture && role == eConsole {
            let _ = self.tx.send(Msg::DefaultChanged { mic: true });
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, key: &PROPERTYKEY) -> Win<()> {
        // a device renamed in Windows' settings (the many other properties change all the time)
        let name = windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
        if key.fmtid == name.fmtid && key.pid == name.pid {
            let _ = self.tx.send(Msg::Devices);
        }
        Ok(())
    }
}

#[implement(IAudioSessionNotification)]
struct SessionNewCb {
    tx: Sender<Msg>,
    endpoint: u64,
}

impl IAudioSessionNotification_Impl for SessionNewCb_Impl {
    fn OnSessionCreated(&self, session: Ref<'_, IAudioSessionControl>) -> Win<()> {
        if let Some(s) = session.cloned() {
            let _ = self.tx.send(Msg::SessionNew(self.endpoint, Free(s)));
        }
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct SessionCb {
    tx: Sender<Msg>,
    sid: u64,
}

impl IAudioSessionEvents_Impl for SessionCb_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Win<()> {
        let _ = self.tx.send(Msg::SessionMeta(self.sid));
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Win<()> {
        let _ = self.tx.send(Msg::SessionMeta(self.sid));
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, volume: f32, mute: BOOL, context: *const GUID) -> Win<()> {
        if unsafe { context.as_ref() } != Some(&OURS) {
            let _ = self.tx.send(Msg::SessionVolume(self.sid, volume, mute.as_bool()));
        }
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Win<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Win<()> {
        Ok(())
    }
    fn OnStateChanged(&self, state: AudioSessionState) -> Win<()> {
        let _ = self.tx.send(Msg::SessionState(self.sid, state));
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Win<()> {
        let _ = self.tx.send(Msg::SessionGone(self.sid));
        Ok(())
    }
}

// Undocumented but long-stable interface Windows' own sound settings use to change the default device.
// Only SetDefaultEndpoint is called; the others hold their places in the table.
#[allow(non_snake_case, dead_code)]
mod policy {
    use windows::core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, HSTRING, PCWSTR};
    use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, ERole};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self) -> HRESULT;
        fn GetDeviceFormat(&self) -> HRESULT;
        fn ResetDeviceFormat(&self) -> HRESULT;
        fn SetDeviceFormat(&self) -> HRESULT;
        fn GetProcessingPeriod(&self) -> HRESULT;
        fn SetProcessingPeriod(&self) -> HRESULT;
        fn GetShareMode(&self) -> HRESULT;
        fn SetShareMode(&self) -> HRESULT;
        fn GetPropertyValue(&self) -> HRESULT;
        fn SetPropertyValue(&self) -> HRESULT;
        fn SetDefaultEndpoint(&self, device_id: PCWSTR, role: ERole) -> HRESULT;
        fn SetEndpointVisibility(&self) -> HRESULT;
    }

    const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    /// Makes a device the default for sounds, media and calls.
    pub fn set_default_endpoint(id: &str) -> windows::core::Result<()> {
        unsafe {
            let config: IPolicyConfig = CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
            let id = HSTRING::from(id);
            for role in [eConsole, eMultimedia, eCommunications] {
                config.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role).ok()?;
            }
            Ok(())
        }
    }
}

// what the thread holds ----------------------------------------------------------------------------

/// The default speakers or microphone, with our ear on its volume.
struct Bound {
    volume: IAudioEndpointVolume,
    cb: IAudioEndpointVolumeCallback,
}

/// Keep the baseline per Windows session. A mixer slider can combine several
/// streams of different volumes and must never be used for restoration.
#[derive(Default, Copy, Clone, Debug, PartialEq)]
enum Duck {
    #[default]
    Idle,
    Applied { original: f32, written: f32, level: u8 },
    Overridden,
}

impl Duck {
    fn plan(self, current: f32, level: Option<u8>, muted: bool) -> (Self, Option<f32>) {
        let original = match self {
            Self::Applied { original, written, .. } if (written - current).abs() < 0.0001 => original,
            Self::Applied { .. } | Self::Overridden => {
                return (if level.is_some() { Self::Overridden } else { Self::Idle }, None);
            }
            Self::Idle if muted || current <= 0. => return (Self::Idle, None),
            Self::Idle => current,
        };
        let Some(level) = level.filter(|&p| p < 100) else {
            return (Self::Idle, (original != current).then_some(original));
        };
        let written = original * (level as f32 / 100.);
        (Self::Applied { original, written, level }, (written != current).then_some(written))
    }
}

impl Session {
    fn attenuate(&mut self, level: Option<u8>) {
        match self.duck {
            Duck::Idle if level.is_none() || self.muted || !self.active => return,
            Duck::Applied { level: old, .. } if level == Some(old) => return,
            Duck::Overridden if level.is_some() => return,
            _ => {}
        }
        // Re-read before restoring, even when a Windows callback is still queued.
        unsafe {
            let Ok(current) = self.volume_control.GetMasterVolume() else { return };
            let (next, write) = self.duck.plan(current, level, self.muted);
            if let Some(v) = write {
                if self.volume_control.SetMasterVolume(v, &OURS).is_err() { return; }
                self.volume = v;
            }
            self.duck = next;
        }
    }
}

#[test]
fn quiet_is_relative_reversible_and_respects_manual_changes() {
    let (q, write) = Duck::Idle.plan(0.20, Some(25), false);
    assert_eq!(write, Some(0.05));
    assert_eq!(q.plan(0.05, Some(25), false).1, None);
    assert_eq!(q.plan(0.05, Some(50), false).1, Some(0.10));
    assert_eq!(q.plan(0.05, None, true).1, Some(0.20));
    assert_eq!(q.plan(0.12, None, false).1, None);
    assert_eq!(Duck::Idle.plan(0.80, Some(25), true).1, None);
    assert_eq!(Duck::Idle.plan(0.80, Some(0), false).1, Some(0.));
}

/// One sound session (an app's streams on one device), with our ear on it.
struct Session {
    duck: Duck,
    sid: u64,
    /// Windows' id for this very session: how one seen twice (listed, and announced) is told apart.
    instance: String,
    ident: String,
    control: IAudioSessionControl2,
    volume_control: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
    events: IAudioSessionEvents,
    pid: u32,
    key: String,
    path: Option<String>,
    system: bool,
    name: String,
    icon: String,
    volume: f32,
    muted: bool,
    active: bool,
}

/// One active speaker, headset or microphone, and the sessions on it.
struct Endpoint {
    eid: u64,
    id: String,
    capture: bool,
    manager: IAudioSessionManager2,
    cb: IAudioSessionNotification,
    sessions: Vec<Session>,
}

struct Worker {
    st: Arc<State>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    en: Option<IMMDeviceEnumerator>,
    client: Option<IMMNotificationClient>,
    out: Option<Bound>,
    mic: Option<Bound>,
    /// Counts the attachments, [output, mic]: a notification from a device we already left is dropped.
    gens: [u32; 2],
    eps: Vec<Endpoint>,
    ids: u64,
    own_pid: u32,
    /// exe path → the app's name (read from the exe once).
    names: HashMap<String, String>,
    /// The apps whose microphone streams we muted (to mute their new ones, and to unmute them at the end).
    mic_muted: Vec<String>,
    quiet: Option<(String, u8)>,
    scan_at: Option<Instant>,
    scan_tries: u8,
    heal_at: Option<Instant>,
    healed: Option<Instant>,
    dirty: bool,
    sessions_dirty: bool,
}

impl Worker {
    fn run(mut self) {
        self.setup();
        self.flush();
        loop {
            let deadline = [self.scan_at, self.heal_at].into_iter().flatten().min();
            let first = match deadline {
                Some(at) => match self.rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match self.rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
            };
            let mut go = true;
            if let Some(m) = first {
                go = self.handle(m);
                // everything that piled up meanwhile, then one snapshot and one wake for the lot
                while go {
                    match self.rx.try_recv() {
                        Ok(m) => go = self.handle(m),
                        Err(_) => break,
                    }
                }
            }
            if !go {
                break;
            }
            self.timers();
            self.flush();
        }
        for path in std::mem::take(&mut self.mic_muted) {
            self.mute_app_mic(&path, false);
        }
        self.teardown();
    }

    fn handle(&mut self, m: Msg) -> bool {
        match m {
            Msg::Stop => return false,
            Msg::Writes => self.apply_writes(),
            Msg::Quiet(next) => {
                if self.quiet.as_ref().map(|q| &q.0) != next.as_ref().map(|q| &q.0) {
                    for session in self.eps.iter_mut().flat_map(|e| &mut e.sessions) {
                        session.attenuate(None);
                    }
                }
                self.quiet = next;
                self.sessions_dirty = true;
            }
            Msg::AppMicMute(path, mute, reply) => {
                let _ = reply.send(self.mute_app_mic(&path, mute));
            }
            Msg::SetDefault(id) => self.set_default(&id),
            Msg::Scan | Msg::Devices => self.scan_soon(),
            Msg::Reinit => {
                self.teardown();
                self.setup();
            }
            Msg::Heal => self.heal_soon(),
            Msg::EndpointVolume { mic, gen, volume, muted } => {
                if gen == self.gens[mic as usize] {
                    self.st.edit(|s| {
                        if mic {
                            if s.mic_muted != muted {
                                s.mic_rev = s.mic_rev.wrapping_add(1);
                            }
                            (s.mic_volume, s.mic_muted) = (volume, muted);
                        } else {
                            if (s.volume - volume).abs() > 0.002 || s.muted != muted {
                                s.volume_rev = s.volume_rev.wrapping_add(1);
                            }
                            (s.volume, s.muted) = (volume, muted);
                        }
                    });
                    self.dirty = true;
                }
            }
            Msg::DefaultChanged { mic } => {
                self.bind(mic, true);
                self.sessions_dirty = true; // the mixer shows the new output's apps
                self.scan_soon();
            }
            Msg::SessionNew(eid, control) => {
                if let Some(i) = self.eps.iter().position(|e| e.eid == eid) {
                    self.add_session(i, control.0);
                    self.sessions_dirty = true;
                }
            }
            Msg::SessionVolume(sid, volume, muted) => {
                if let Some(s) = self.session(sid) {
                    (s.volume, s.muted) = (volume, muted);
                    self.sessions_dirty = true;
                }
            }
            Msg::SessionState(sid, state) => {
                if state == AudioSessionStateExpired {
                    self.remove_session(sid);
                } else if let Some(s) = self.session(sid) {
                    s.active = state == AudioSessionStateActive;
                    self.sessions_dirty = true;
                }
            }
            Msg::SessionMeta(sid) => {
                if let Some(s) = self.session(sid) {
                    let (control, path, system) = (s.control.clone(), s.path.clone(), s.system);
                    let (name, icon) = self.name_of(&control, path.as_deref(), system);
                    if let Some(s) = self.session(sid) {
                        (s.name, s.icon) = (name, icon);
                    }
                    self.sessions_dirty = true;
                }
            }
            Msg::SessionGone(sid) => {
                // cut off (its device went, or changed format): the app may carry on in the same session
                // without a word, so the lists are read again once things settle
                self.remove_session(sid);
                self.scan_soon();
            }
        }
        true
    }

    fn timers(&mut self) {
        let now = Instant::now();
        if self.heal_at.is_some_and(|at| at <= now) {
            self.healed = Some(now);
            pixo_core::log!("audio: Windows' audio stopped answering: attaching again");
            self.teardown();
            self.setup();
            self.st.sick.store(false, Ordering::Relaxed);
        }
        if self.scan_at.is_some_and(|at| at <= now) {
            self.scan_at = None;
            if self.scan() {
                self.scan_tries = 0;
            } else if self.scan_tries < 3 {
                // Windows can be busy right after a device change: try again shortly instead of showing nothing
                self.scan_tries += 1;
                self.scan_at = Some(now + Duration::from_millis(300));
            } else {
                self.scan_tries = 0;
            }
        }
    }

    /// One snapshot and one wake for everything that changed since the last.
    fn flush(&mut self) {
        if self.sessions_dirty {
            self.sessions_dirty = false;
            self.rebuild_apps();
            self.dirty = true;
        }
        if self.dirty {
            self.dirty = false;
            (self.st.wake)();
        }
    }

    /// Attaches again in a second (Windows' audio needs a moment to come back), at most every ten.
    fn heal_soon(&mut self) {
        let now = Instant::now();
        let at = self.healed.map_or(now, |t| t + Duration::from_secs(10)).max(now + Duration::from_secs(1));
        self.heal_at.get_or_insert(at);
    }

    fn scan_soon(&mut self) {
        self.scan_at = Some(Instant::now() + QUIET);
    }

    // attaching ------------------------------------------------------------------------------------

    fn setup(&mut self) {
        let started = Instant::now();
        match unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(en) => {
                let client: IMMNotificationClient = DeviceCb { tx: self.tx.clone() }.into();
                if let Err(e) = unsafe { en.RegisterEndpointNotificationCallback(&client) } {
                    pixo_core::log!("audio: device changes won't be heard: {e}");
                }
                self.en = Some(en);
                self.client = Some(client);
            }
            // (Windows' audio service is off: the next reinit tries again)
            Err(e) => pixo_core::log!("audio: no device list: {e}"),
        }
        self.bind(false, false);
        self.bind(true, false);
        self.scan();
        self.st.edit(|s| s.ready = true);
        self.dirty = true;
        self.sessions_dirty = true;
        let (outs, ins) = {
            let s = lock(&self.st.snap);
            (s.outputs.len(), s.inputs.len())
        };
        pixo_core::log!("audio: {outs} outputs, {ins} inputs, {} sessions ({} ms)", self.eps.iter().map(|e| e.sessions.len()).sum::<usize>(), started.elapsed().as_millis());
    }

    fn teardown(&mut self) {
        for ep in std::mem::take(&mut self.eps) {
            drop_endpoint(ep);
        }
        lock(&self.st.app_meters).clear();
        *lock(&self.st.out_meter) = None;
        *lock(&self.st.mic_meter) = None;
        for b in [self.out.take(), self.mic.take()].into_iter().flatten() {
            unsafe {
                let _ = b.volume.UnregisterControlChangeNotify(&b.cb);
            }
        }
        if let (Some(en), Some(client)) = (self.en.take(), self.client.take()) {
            unsafe {
                let _ = en.UnregisterEndpointNotificationCallback(&client);
            }
        }
        self.scan_at = None;
        self.heal_at = None;
    }

    /// Attaches to the default speakers (or microphone): its volume, our ear on it, its meter.
    fn bind(&mut self, mic: bool, notify: bool) {
        let slot = if mic { &mut self.mic } else { &mut self.out };
        if let Some(b) = slot.take() {
            unsafe {
                let _ = b.volume.UnregisterControlChangeNotify(&b.cb);
            }
        }
        self.gens[mic as usize] += 1;
        let gen = self.gens[mic as usize];
        let (flow, role) = if mic { (eCapture, eConsole) } else { (eRender, eMultimedia) };

        // (no default device at all is an ordinary answer here: a PC with nothing plugged in)
        let dev = self.en.as_ref().and_then(|en| unsafe { en.GetDefaultAudioEndpoint(flow, role) }.ok());
        let attached = dev.and_then(|dev| match self.attach(&dev, mic, gen) {
            Ok(a) => Some(a),
            Err(e) => {
                pixo_core::log!("audio: can't attach to the default {}: {e}", if mic { "microphone" } else { "output" });
                None
            }
        });

        let Some((bound, meter, channels, id, name, headphones, volume, muted)) = attached else {
            if mic {
                *lock(&self.st.mic_meter) = None;
            } else {
                *lock(&self.st.out_meter) = None;
            }
            self.st.edit(|s| {
                if mic {
                    (s.has_mic, s.mic_id, s.mic_name) = (false, String::new(), String::new());
                } else {
                    (s.has_output, s.output_id, s.output_name, s.output_is_headphones) = (false, String::new(), String::new(), false);
                }
            });
            self.dirty = true;
            return;
        };
        if mic {
            *lock(&self.st.mic_meter) = meter.map(Free);
            self.mic = Some(bound);
        } else {
            *lock(&self.st.out_meter) = meter.map(|m| (Free(m), channels));
            self.out = Some(bound);
        }
        self.st.edit(|s| {
            if mic {
                if notify && s.mic_id != id {
                    s.mic_rev = s.mic_rev.wrapping_add(1);
                }
                (s.has_mic, s.mic_id, s.mic_name, s.mic_volume, s.mic_muted) = (true, id, name, volume, muted);
            } else {
                if notify && s.output_id != id {
                    s.output_rev = s.output_rev.wrapping_add(1);
                }
                (s.has_output, s.output_id, s.output_name, s.output_is_headphones, s.volume, s.muted) = (true, id, name, headphones, volume, muted);
            }
        });
        self.dirty = true;
    }

    #[allow(clippy::type_complexity)]
    fn attach(&self, dev: &IMMDevice, mic: bool, gen: u32) -> Win<(Bound, Option<IAudioMeterInformation>, u32, String, String, bool, f32, bool)> {
        unsafe {
            let id = take(dev.GetId()?);
            let volume: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            let level = volume.GetMasterVolumeLevelScalar()?;
            let muted = volume.GetMute()?.as_bool();
            let cb: IAudioEndpointVolumeCallback = VolumeCb { tx: self.tx.clone(), mic, gen }.into();
            volume.RegisterControlChangeNotify(&cb)?;
            let meter: Option<IAudioMeterInformation> = dev.Activate(CLSCTX_ALL, None).ok();
            // its meter is switched on here: the first read can take a moment, and the UI's reads stay quick
            let channels = meter.as_ref().map_or(0, |m| {
                let _ = m.GetPeakValue();
                m.GetMeteringChannelCount().unwrap_or(0)
            });
            let (name, headphones) = describe(dev);
            Ok((Bound { volume, cb }, meter, channels, id, name, headphones, level, muted))
        }
    }

    // devices --------------------------------------------------------------------------------------

    /// Reads the lists of speakers and microphones, and follows the sessions on each. False if Windows
    /// couldn't be asked (the lists keep what they had).
    fn scan(&mut self) -> bool {
        let Some(en) = self.en.clone() else { return true };
        let mut ok = true;
        let mut live: Vec<(String, bool, IMMDevice)> = vec![];
        for mic in [false, true] {
            let (flow, role) = if mic { (eCapture, eConsole) } else { (eRender, eMultimedia) };
            let default = unsafe { en.GetDefaultAudioEndpoint(flow, role).and_then(|d| d.GetId()) }.map(take).unwrap_or_default();
            let all = match unsafe { en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) } {
                Ok(all) => all,
                Err(e) => {
                    pixo_core::log!("audio: device scan failed ({}): {e}", if mic { "inputs" } else { "outputs" });
                    ok = false;
                    continue;
                }
            };
            let mut list = vec![];
            for i in 0..unsafe { all.GetCount() }.unwrap_or(0) {
                // one odd device (a virtual cable, a headset half connected) shouldn't hide the rest
                let Ok(dev) = (unsafe { all.Item(i) }) else { continue };
                let Ok(id) = unsafe { dev.GetId() }.map(take) else { continue };
                let (name, is_headphones) = describe(&dev);
                list.push(Device { is_default: id == default, id: id.clone(), name, is_headphones });
                live.push((id, mic, dev));
            }
            self.st.edit(|s| if mic { s.inputs = list } else { s.outputs = list });
            self.dirty = true;
        }
        if !ok {
            return false;
        }
        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.eps).into_iter().partition(|e| live.iter().any(|l| l.0 == e.id));
        self.eps = keep;
        gone.into_iter().for_each(drop_endpoint);
        for (id, capture, dev) in live {
            match self.eps.iter().position(|e| e.id == id) {
                Some(i) => self.resync(i),
                None => self.track(&dev, id, capture),
            }
        }
        self.sessions_dirty = true;
        true
    }

    fn set_default(&mut self, id: &str) {
        if let Err(e) = policy::set_default_endpoint(id) {
            pixo_core::log!("audio: Windows refused the new default device: {e}");
            self.scan_soon(); // the tick goes back where it was
        }
    }

    // sessions -------------------------------------------------------------------------------------

    fn next_id(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }

    /// Starts following the sessions on a device.
    fn track(&mut self, dev: &IMMDevice, id: String, capture: bool) {
        let eid = self.next_id();
        let cb: IAudioSessionNotification = SessionNewCb { tx: self.tx.clone(), endpoint: eid }.into();
        let manager = unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).and_then(|m| m.RegisterSessionNotification(&cb).map(|_| m)) };
        match manager {
            Ok(manager) => {
                self.eps.push(Endpoint { eid, id, capture, manager, cb, sessions: vec![] });
                // (reading the list is also what makes Windows start announcing new sessions)
                self.resync(self.eps.len() - 1);
            }
            Err(e) => pixo_core::log!("audio: can't follow the apps on a device: {e}"),
        }
    }

    /// Reads a device's sessions as Windows lists them now: new ones are followed, vanished ones dropped.
    fn resync(&mut self, i: usize) {
        let list = match unsafe { self.eps[i].manager.GetSessionEnumerator() } {
            Ok(l) => l,
            Err(e) => {
                pixo_core::log!("audio: can't list a device's apps: {e}");
                return;
            }
        };
        let mut listed = vec![];
        for k in 0..unsafe { list.GetCount() }.unwrap_or(0) {
            if let Ok(control) = unsafe { list.GetSession(k) } {
                listed.extend(self.add_session(i, control));
            }
        }
        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.eps[i].sessions).into_iter().partition(|s| listed.contains(&s.instance));
        self.eps[i].sessions = keep;
        gone.into_iter().for_each(drop_session);
    }

    /// Follows a session (or refreshes one already followed). Its instance id if it's one of ours now.
    fn add_session(&mut self, i: usize, control: IAudioSessionControl) -> Option<String> {
        unsafe {
            let control: IAudioSessionControl2 = control.cast().ok()?;
            let instance = take(control.GetSessionInstanceIdentifier().ok()?);
            let state = control.GetState().ok()?;
            if state == AudioSessionStateExpired {
                return None;
            }
            let volume_control: ISimpleAudioVolume = control.cast().ok()?;
            let volume = volume_control.GetMasterVolume().unwrap_or(1.0);
            let muted = volume_control.GetMute().map(|m| m.as_bool()).unwrap_or(false);
            if let Some(s) = self.eps[i].sessions.iter_mut().find(|s| s.instance == instance) {
                (s.volume, s.muted, s.active) = (volume, muted, state == AudioSessionStateActive);
                return Some(instance);
            }

            let system = control.IsSystemSoundsSession() == S_OK;
            let pid = control.GetProcessId().unwrap_or(0);
            if !system && (pid == 0 || pid == self.own_pid) {
                return None; // (Pixo's own sounds aren't an app in the mixer, nor its mic check a recording)
            }
            let ident = take(control.GetSessionIdentifier().unwrap_or_default());
            let path = if system { None } else { app_path(pid) };
            let key = if system { "system".to_string() } else { path.clone().unwrap_or_else(|| format!("pid:{pid}")) };
            let (name, icon) = self.name_of(&control, path.as_deref(), system);
            let name = if name.is_empty() { exe_in_ident(&ident).unwrap_or_default() } else { name };

            let sid = self.next_id();
            let events: IAudioSessionEvents = SessionCb { tx: self.tx.clone(), sid }.into();
            control.RegisterAudioSessionNotification(&events).ok()?;
            let ep = &mut self.eps[i];
            let mut muted = muted;
            if ep.capture && !muted && self.mic_muted.iter().any(|p| p.eq_ignore_ascii_case(&key)) && volume_control.SetMute(true, &OURS).is_ok() {
                muted = true; // an app we muted opened a new stream
            }
            ep.sessions.push(Session {
                duck: Duck::default(),
                sid,
                instance: instance.clone(),
                ident,
                meter: control.cast().ok(),
                control,
                volume_control,
                events,
                pid,
                key,
                path,
                system,
                name,
                icon,
                volume,
                muted,
                active: state == AudioSessionStateActive,
            });
            Some(instance)
        }
    }

    /// What to call a session, and the icon it chose (usually none). An app is called what its exe says
    /// ("Spotify"); the name a session gives itself is for those without one (Windows' system sounds).
    fn name_of(&mut self, control: &IAudioSessionControl2, path: Option<&str>, system: bool) -> (String, String) {
        let icon = unsafe { control.GetIconPath() }.map(take).unwrap_or_default();
        if let Some(path) = path {
            let name = self.names.entry(path.to_string()).or_insert_with(|| {
                let stem = file_name(path);
                let stem = stem.strip_suffix(".exe").or(stem.strip_suffix(".EXE")).unwrap_or(stem);
                // some apps describe themselves as their file ("Notepad.exe"): show just the name
                let said = file_description(path).unwrap_or_default();
                let said = said.strip_suffix(".exe").or(said.strip_suffix(".EXE")).unwrap_or(&said).trim();
                if said.is_empty() { stem.to_string() } else { said.to_string() }
            });
            return (name.clone(), icon);
        }
        let said = indirect(unsafe { control.GetDisplayName() }.map(take).unwrap_or_default());
        (if said.is_empty() && system { "System Sounds".to_string() } else { said }, icon)
    }

    fn session(&mut self, sid: u64) -> Option<&mut Session> {
        self.eps.iter_mut().flat_map(|e| e.sessions.iter_mut()).find(|s| s.sid == sid)
    }

    fn remove_session(&mut self, sid: u64) {
        for ep in &mut self.eps {
            if let Some(k) = ep.sessions.iter().position(|s| s.sid == sid) {
                drop_session(ep.sessions.remove(k));
                self.sessions_dirty = true;
                return;
            }
        }
    }

    /// The mixer (the default output's sessions, one entry per app), who records, who plays.
    fn rebuild_apps(&mut self) {
        let output = lock(&self.st.snap).output_id.clone();
        let (mut apps, mut meters, mut recording, mut playing): (Vec<App>, Vec<_>, Vec<String>, Vec<String>) = Default::default();
        for ep in &mut self.eps {
            for s in &mut ep.sessions {
                if !ep.capture {
                    let level = self.quiet.as_ref().and_then(|(key, level)| {
                        (ep.id == output && !s.system && s.path.is_some()
                            && !s.key.eq_ignore_ascii_case(key)).then_some(*level)
                    });
                    s.attenuate(level);
                }
                if let (true, Some(path)) = (s.active && !s.system, &s.path) {
                    let list = if ep.capture { &mut recording } else { &mut playing };
                    if !list.iter().any(|p| p.eq_ignore_ascii_case(path)) {
                        list.push(path.clone());
                    }
                }
                if ep.capture || ep.id != output {
                    continue;
                }
                if let Some(m) = &s.meter {
                    meters.push((s.key.clone(), Free(m.clone())));
                }
                match apps.iter_mut().find(|a| a.key.eq_ignore_ascii_case(&s.key)) {
                    Some(a) => {
                        a.volume = a.volume.max(s.volume);
                        a.muted &= s.muted;
                        a.active |= s.active;
                    }
                    None => apps.push(App {
                        key: s.key.clone(),
                        path: s.path.clone(),
                        name: s.name.clone(),
                        icon: s.icon.clone(),
                        pid: s.pid,
                        ident: s.ident.clone(),
                        is_system: s.system,
                        volume: s.volume,
                        muted: s.muted,
                        active: s.active,
                    }),
                }
            }
        }
        *lock(&self.st.app_meters) = meters;
        // a slider still moving keeps what it shows
        let wanted = lock(&self.st.wanted);
        for (key, volume, mute) in &wanted.apps {
            if let Some(a) = apps.iter_mut().find(|a| a.key.eq_ignore_ascii_case(key)) {
                overlay(a, *volume, *mute);
            }
        }
        self.st.edit(|s| (s.apps, s.recording, s.playing) = (apps, recording, playing));
    }

    // writes ---------------------------------------------------------------------------------------

    fn apply_writes(&mut self) {
        let w = std::mem::take(&mut *lock(&self.st.wanted));
        for (mic, volume, mute) in [(false, w.volume, w.mute), (true, w.mic_volume, w.mic_mute)] {
            if volume.is_none() && mute.is_none() {
                continue;
            }
            let Some(b) = (if mic { &self.mic } else { &self.out }) else { continue };
            let mut done = Ok(());
            unsafe {
                if let Some(m) = mute {
                    done = b.volume.SetMute(m, &OURS);
                }
                if let Some(v) = volume {
                    done = done.and(b.volume.SetMasterVolumeLevelScalar(v, &OURS));
                }
            }
            if let Err(e) = &done {
                pixo_core::log!("audio: Windows refused a volume change: {e}");
                self.heal_soon(); // the device may be gone, or Windows' audio restarted
            }
            self.settle(mic);
        }

        let output = lock(&self.st.snap).output_id.clone();
        let mut failed = false;
        for (key, volume, mute) in w.apps {
            for s in self.eps.iter_mut().filter(|e| !e.capture && e.id == output).flat_map(|e| e.sessions.iter_mut()).filter(|s| s.key.eq_ignore_ascii_case(&key)) {
                unsafe {
                    if let Some(m) = mute {
                        match s.volume_control.SetMute(m, &OURS) {
                            Ok(()) => s.muted = m,
                            Err(_) => failed = true,
                        }
                    }
                    if let Some(v) = volume {
                        match s.volume_control.SetMasterVolume(v, &OURS) {
                            Ok(()) => s.volume = v,
                            Err(_) => failed = true,
                        }
                        // dragging up unmutes, like Windows' own mixer
                        if s.muted && v > 0.0 && mute.is_none() && s.volume_control.SetMute(false, &OURS).is_ok() {
                            s.muted = false;
                        }
                    }
                }
            }
        }
        if failed {
            self.sessions_dirty = true; // (the mixer goes back to what Windows really has)
        }
    }

    /// After a write of ours: what the device really took (a headset has its own, coarser steps), unless a
    /// newer value is already waiting.
    fn settle(&mut self, mic: bool) {
        let Some(b) = (if mic { &self.mic } else { &self.out }) else { return };
        let (Ok(volume), Ok(muted)) = (unsafe { b.volume.GetMasterVolumeLevelScalar() }, unsafe { b.volume.GetMute() }) else { return };
        let muted = muted.as_bool();
        let wanted = lock(&self.st.wanted);
        let moving = if mic { wanted.mic_volume.is_some() || wanted.mic_mute.is_some() } else { wanted.volume.is_some() || wanted.mute.is_some() };
        if moving {
            return;
        }
        let mut changed = false;
        self.st.edit(|s| {
            let (v, m) = if mic { (&mut s.mic_volume, &mut s.mic_muted) } else { (&mut s.volume, &mut s.muted) };
            changed = (*v - volume).abs() > 0.0005 || *m != muted;
            (*v, *m) = (volume, muted);
        });
        self.dirty |= changed;
    }

    /// Mutes (or unmutes) one app's microphone streams on every microphone. True if it had one.
    fn mute_app_mic(&mut self, path: &str, mute: bool) -> bool {
        self.mic_muted.retain(|p| !p.eq_ignore_ascii_case(path));
        if mute {
            self.mic_muted.push(path.to_string());
        }
        let mut any = false;
        for s in self.eps.iter_mut().filter(|e| e.capture).flat_map(|e| e.sessions.iter_mut()).filter(|s| s.key.eq_ignore_ascii_case(path)) {
            if unsafe { s.volume_control.SetMute(mute, &OURS) }.is_ok() {
                s.muted = mute;
                any = true;
            }
        }
        any
    }
}

// (Windows keeps a pointer to each callback until told otherwise: always unregistered before the drop)

fn drop_session(mut s: Session) {
    s.attenuate(None);
    unsafe {
        let _ = s.control.UnregisterAudioSessionNotification(&s.events);
    }
}

fn drop_endpoint(ep: Endpoint) {
    ep.sessions.into_iter().for_each(drop_session);
    unsafe {
        let _ = ep.manager.UnregisterSessionNotification(&ep.cb);
    }
}

/// The exe's name inside a session id ("{0.0.0.00000000}.{guid}|\Device\HarddiskVolume3\Apps\Game.exe%b{...}"):
/// what to call an app Windows won't let us ask about.
fn exe_in_ident(ident: &str) -> Option<String> {
    let path = ident.split('|').nth(1)?.split("%b").next()?;
    let name = file_name(path);
    let name = name.strip_suffix(".exe").or(name.strip_suffix(".EXE")).unwrap_or(name);
    (!name.is_empty() && name.len() < 80 && !name.starts_with('#')).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn name_from_a_session_id() {
        let id = r"{0.0.0.00000000}.{2f8c2a31-6a0e-4f1c-9d7d-0a2b6f1e3c55}|\Device\HarddiskVolume3\Program Files\Game\Game.exe%b{00000000-0000-0000-0000-000000000000}";
        assert_eq!(super::exe_in_ident(id).as_deref(), Some("Game"));
        assert_eq!(super::exe_in_ident("{0.0.0.00000000}.{x}|#%b{y}"), None);
        assert_eq!(super::exe_in_ident(""), None);
    }
}
