//! Made-up data for screenshots: a laptop playing a song, a desktop doing nothing, a call, the lists.

use std::sync::Arc;
use std::time::Duration;

use pixo_media::songid::{FindState, Progress, SongMatch, Source};
use pixo_power::bluetooth::link::BtNearby;
use pixo_power::bluetooth::{BtDevice, BtSnapshot};
use pixo_power::brightness::{BrightnessSnapshot, MonitorSnapshot};
use pixo_power::devices::{BatteryState, DeviceBattery, DeviceKind};
use pixo_power::power::{PowerMode, PowerSnapshot};
use pixo_power::radio::RadioSnapshot;
use pixo_power::wifi::WifiNet;
use pixo_ui::pt;

use crate::sheet::{Kind, Sheet};
use crate::{CallCard, HomeFeed, HomePage, Sample, State};

fn playing() -> pixo_media::Snapshot {
    let player = pixo_media::Player { id: 1, app_id: "Spotify.exe".into(), app_name: "Spotify".into(), exe: "Spotify.exe".into(), title: "Midnight City".into(), artist: "M83".into(), playing: true, ..Default::default() };
    pixo_media::Snapshot {
        ready: true,
        players: vec![player],
        current: Some(1),
        source_app: "Spotify.exe".into(),
        exe: "Spotify.exe".into(),
        title: "Midnight City".into(),
        artist: "M83".into(),
        playing: true,
        has_timeline: true,
        duration: Duration::from_secs(243),
        position: Duration::from_secs(87),
        rate: 1.0,
        can_seek: true,
        can_next: true,
        can_previous: true,
        ..Default::default()
    }
}

fn audio() -> pixo_audio::Snapshot {
    let dev = |id: &str, name: &str, head: bool, def: bool| pixo_audio::Device { id: id.into(), name: name.into(), is_headphones: head, is_default: def };
    let app = |key: &str, name: &str, volume: f32, muted: bool, active: bool, system: bool| pixo_audio::App { key: key.into(), name: name.into(), volume, muted, active, is_system: system, ..Default::default() };
    pixo_audio::Snapshot {
        ready: true,
        has_output: true,
        volume: 0.62,
        output_name: "Speakers (Realtek Audio)".into(),
        has_mic: true,
        mic_volume: 0.8,
        outputs: vec![dev("a", "Speakers (Realtek Audio)", false, true), dev("b", "Headphones (WH-1000XM4 Stereo)", true, false), dev("c", "DELL U2723QE (NVIDIA High Definition Audio)", false, false)],
        inputs: vec![dev("m", "Microphone Array (Realtek Audio)", false, true), dev("n", "Headset (WH-1000XM4 Hands-Free)", true, false)],
        apps: vec![app("spotify", "Spotify", 0.8, false, true, false), app("chrome", "Google Chrome", 0.45, false, true, false), app("discord", "Discord", 0.6, true, false, false), app("system", "System Sounds", 1.0, false, false, true)],
        ..Default::default()
    }
}

fn laptop() -> State {
    let buds = BtDevice { id: "bt1".into(), name: "WH-1000XM4".into(), connected: true, category: "Audio.Headphones".into(), battery: Some(80), ..Default::default() };
    let pad = BtDevice { id: "bt2".into(), name: "Xbox Wireless Controller".into(), connected: false, category: "Input.Gaming".into(), ..Default::default() };
    let keys = BtDevice { id: "bt3".into(), name: "MX Keys Mini".into(), connected: true, category: "Input.Keyboard".into(), battery: Some(12), ..Default::default() };
    State {
        media: Arc::new(playing()),
        audio: Arc::new(audio()),
        power: PowerSnapshot { has_battery: true, percent: 78, on_battery: true, status: "On battery", mode: PowerMode::Balanced, time_left_secs: Some(4 * 3600 + 1200), watts: Some(9.4), ..Default::default() },
        brightness: BrightnessSnapshot { supported: true, level: 70 },
        monitor: MonitorSnapshot::default(),
        radio: RadioSnapshot { has_wifi: true, has_bluetooth: true, wifi_on: true, bluetooth_on: true, airplane_on: false, network_name: Some("Atelier".into()), ..Default::default() },
        bt: BtSnapshot { ready: true, paired: vec![buds.clone(), keys.clone(), pad], connected: vec![buds.clone(), keys], primary: Some(buds) },
        focus: Default::default(),
        batteries: vec![
            DeviceBattery { kind: DeviceKind::Mouse, name: "G Pro X Superlight".into(), level: Some(64), charging: false, state: BatteryState::Live, at: None },
            DeviceBattery { kind: DeviceKind::Headset, name: "WH-1000XM4".into(), level: Some(80), charging: true, state: BatteryState::Live, at: None },
            DeviceBattery { kind: DeviceKind::Keyboard, name: "MX Keys Mini".into(), level: Some(12), charging: false, state: BatteryState::Live, at: None },
        ],
        app_volume: Some(("spotify".into(), 0.8)),
    }
}

fn net(ssid: &str, signal: i32, secured: bool, saved: bool) -> WifiNet {
    WifiNet { ssid: ssid.into(), signal, secured, saved, auth: if secured { 4 } else { 0 }, connectable: true, profile_name: saved.then(|| ssid.to_string()), ..Default::default() }
}

pub(crate) fn page(kind: Sample) -> HomePage {
    let mut s = laptop();
    // the tile a sheet zooms out of: irrelevant once it has settled
    let origin = pt(60.0, 100.0);
    match kind {
        Sample::Idle => {
            s.media = Arc::new(pixo_media::Snapshot { ready: true, ..Default::default() });
            s.app_volume = None;
            s.power = PowerSnapshot { status: "No battery", ..Default::default() };
            s.brightness = BrightnessSnapshot::default();
            s.radio.has_bluetooth = false;
            s.radio.network_name = None;
            s.batteries.clear();
        }
        Sample::Monitor => {
            s.monitor = MonitorSnapshot { supported: true, level: 45, name: "DELL U2723QE".into(), count: 1 };
            s.power.charging = true;
            s.power.on_battery = false;
            s.power.status = "Charging";
            s.power.mode = PowerMode::Performance;
            s.focus.on = true;
            let mut a = audio();
            a.mic_muted = true;
            a.output_is_headphones = true;
            s.audio = Arc::new(a);
            Arc::make_mut(&mut s.media).playing = false;
        }
        _ => {}
    }
    let mut p = HomePage::with_state(s);
    match kind {
        Sample::Call => {
            p.set_feed(HomeFeed { call: Some(CallCard { name: "Discord".into(), seconds: 754, voice: 0.6, ..Default::default() }), ..Default::default() });
        }
        Sample::Outputs => p.dev_open = true,
        Sample::Mixer => {
            p.dev_open = true;
            p.dev_tab = 2;
        }
        Sample::Wifi | Sample::WifiPassword => {
            p.sheet = Sheet::sample(Kind::Wifi, origin);
            p.sheet.current = Some("Atelier".into());
            p.sheet.nets = vec![net("Atelier", 88, true, true), net("Maison", 72, true, true), net("Café du Coin", 61, true, false), net("Guest", 40, false, false), net("Imprimante-5G", 22, true, false)];
            if kind == Sample::WifiPassword {
                p.sheet.net_open = Some("Café du Coin".into());
                p.sheet.note = Some(("Café du Coin".into(), "Wrong password".into()));
            }
        }
        Sample::WifiOff => {
            p.s.radio.wifi_on = false;
            p.s.radio.network_name = None;
            p.sheet = Sheet::sample(Kind::Wifi, origin);
        }
        Sample::Bluetooth => {
            p.sheet = Sheet::sample(Kind::Bt, origin);
            p.sheet.bt_scanning = true;
            p.sheet.busy.insert("bt2".into());
            p.sheet.nearby = vec![BtNearby { id: "n1".into(), name: "JBL Flip 6".into(), signal: Some(-50), low_energy: false, category: "Audio.Speakers".into() }, BtNearby { id: "n2".into(), name: "Pixel 9".into(), signal: Some(-62), low_energy: false, category: "Communication.Phone".into() }];
        }
        Sample::SongListening => p.song.sample = Some(FindState::Listening(Progress { source: Source::Pc, seconds: 4.0, level: 0.7 })),
        Sample::SongFound => {
            p.feed.ai_chat = true;
            p.song.sample = Some(FindState::Found(SongMatch { title: "Outro".into(), artist: "M83".into(), url: String::new(), cover_url: None, album: Some("Hurry Up, We're Dreaming".into()) }));
        }
        _ => {}
    }
    p
}
