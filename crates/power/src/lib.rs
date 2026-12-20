//! Battery and power mode, brightness, wireless devices' batteries, Bluetooth, Wi-Fi and airplane mode, Focus, mic/camera in use.

mod ffi;
mod hid;
mod worker;

pub mod bluetooth;
pub mod brightness;
pub mod devices;
pub mod focus;
pub mod hub;
pub mod keepalive;
pub mod power;
pub mod privacy;
pub mod radio;
pub mod wifi;

pub use hub::hub_available;

use windows_core::GUID;

/// The power settings the app's window registers for (`RegisterPowerSettingNotification`, once each, with
/// `DEVICE_NOTIFY_WINDOW_HANDLE`); it then forwards every `WM_POWERBROADCAST` to
/// [`power::PowerService::on_power_broadcast`] and [`brightness::Brightness::on_power_broadcast`].
pub const POWER_GUIDS: [GUID; 6] = [
    power::GUID_ACDC_POWER_SOURCE,
    power::GUID_BATTERY_PERCENTAGE_REMAINING,
    power::GUID_POWER_SAVING_STATUS,
    power::GUID_ENERGY_SAVER_STATUS,
    brightness::GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS,
    brightness::GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS,
];
