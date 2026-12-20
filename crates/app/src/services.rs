//! The services the notch reads from, started once.

use pixo_core::Wake;
use std::sync::Arc;

use crate::view::{Live, Song};

pub struct Services {
    pub radio: Arc<pixo_power::radio::RadioService>,
    pub bluetooth: Arc<pixo_power::bluetooth::BluetoothService>,
    pub devices: Arc<pixo_power::devices::DeviceBatteryService>,
    pub audio: Arc<pixo_audio::Audio>,
    pub media: pixo_media::Media,
    pub web_link: Option<pixo_media::WebLink>,
    pub power: Arc<pixo_power::power::PowerService>,
    pub focus: Arc<pixo_power::focus::FocusService>,
    pub hw: Arc<pixo_hw::Monitor>,
}

impl Services {
    pub fn start(wake: Wake, device_hub: bool) -> Services {
        // An isolated test copy must not claim the browser extension port.
        let link = (!pixo_core::paths::is_test_copy()).then(|| pixo_media::WebLink::start(wake.clone()));
        Services {
            // Connections and low-battery events matter before Home opens.
            radio: Arc::new(pixo_power::radio::RadioService::new(wake.clone())),
            bluetooth: Arc::new(pixo_power::bluetooth::BluetoothService::new(wake.clone())),
            devices: Arc::new(pixo_power::devices::DeviceBatteryService::with_hub(wake.clone(), device_hub)),
            audio: Arc::new(pixo_audio::Audio::new(wake.clone())),
            web_link: link.clone(),
            media: pixo_media::Media::start(wake.clone(), link),
            power: Arc::new(pixo_power::power::PowerService::new(wake.clone())),
            focus: Arc::new(pixo_power::focus::FocusService::new(wake.clone())),
            hw: Arc::new(pixo_hw::Monitor::new(wake)),
        }
    }

    pub fn home(&self, wake: Wake) -> pixo_page_home::HomePage {
        use pixo_power::brightness::{Brightness, MonitorBrightness};
        let radio = self.radio.clone();
        let audio = self.audio.clone();
        let media = self.media.clone();
        let power = self.power.clone();
        let focus = self.focus.clone();
        let devices = self.devices.clone();
        let bluetooth = self.bluetooth.clone();
        pixo_page_home::HomePage::deferred(wake.clone(), move || pixo_page_home::Services {
            audio, media, power, focus, devices,
            brightness: Arc::new(Brightness::new(wake.clone())),
            monitor: Arc::new(MonitorBrightness::new(wake.clone())),
            radio,
            bluetooth,
        })
    }

    /// What the notch itself shows, as plain values.
    pub fn live(&self, show_song: bool) -> Live {
        let p = self.power.snapshot();
        let song = if show_song {
            self.media.playing_cover().map(|(track_serial, art_serial, art, accent)| Song { playing: true, art, track_serial, art_serial, accent })
        } else { None };
        // Audio levels are sampled by the renderer only while the media pill is visible.
        Live { saver: p.has_battery && p.saver, battery: p.has_battery.then_some((p.percent as f32 / 100.0, p.charging || p.plugged_in)), cpu: self.hw.cpu(), song, level: 0.0 }
    }
}
