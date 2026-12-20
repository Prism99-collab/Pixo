//! Prints every snapshot this crate produces, on the real PC. Read-only: the only setters it calls write the value
//! that is already there (brightness, power mode). `cargo run -p pixo-power --example power-probe`
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use pixo_power::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_core::GUID;

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    wndproc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
    cls_extra: i32,
    wnd_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
}
#[repr(C)]
#[derive(Default)]
struct MSG {
    hwnd: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: [i32; 2],
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterClassW(c: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, instance: isize, param: *const c_void) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn PeekMessageW(msg: *mut MSG, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> isize;
    fn RegisterPowerSettingNotification(recipient: isize, guid: *const GUID, flags: u32) -> isize;
    fn GetForegroundWindow() -> isize;
    fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
}

struct Services {
    power: power::PowerService,
    bri: brightness::Brightness,
}
static mut SERVICES: *const Services = std::ptr::null();

unsafe extern "system" fn wndproc(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize {
    if msg == power::WM_POWERBROADCAST {
        if wparam == 0x8013 && lparam != 0 {
            let g = std::ptr::read_unaligned(lparam as *const GUID);
            let len = std::ptr::read_unaligned((lparam as *const u8).add(16) as *const u32);
            let data = if len >= 4 { std::ptr::read_unaligned((lparam as *const u8).add(20) as *const u32) } else { u32::MAX };
            println!("  WM_POWERBROADCAST setting {g:?} = {data}");
        } else {
            println!("  WM_POWERBROADCAST wparam 0x{wparam:X}");
        }
        if let Some(s) = SERVICES.as_ref() {
            s.power.on_power_broadcast(wparam, lparam);
            s.bri.on_power_broadcast(wparam, lparam);
        }
        return 1;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn pump(d: Duration) {
    let end = Instant::now() + d;
    let mut m = MSG::default();
    while Instant::now() < end {
        unsafe {
            while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                DispatchMessageW(&m);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn main() {
    let t0 = Instant::now();
    let wakes = Arc::new(AtomicU32::new(0));
    let w = wakes.clone();
    let wake: pixo_core::Wake = Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });

    let services = Box::leak(Box::new(Services { power: power::PowerService::new(wake.clone()), bri: brightness::Brightness::new(wake.clone()) }));
    unsafe { SERVICES = services };
    let s = &*services;
    let mon = brightness::MonitorBrightness::new(wake.clone());
    let radio = radio::RadioService::new(wake.clone());
    let privacy = privacy::PrivacyService::new(wake.clone());
    let focus = focus::FocusService::new(wake.clone());
    let bt = bluetooth::BluetoothService::new(wake.clone());
    let devices = devices::DeviceBatteryService::new(wake.clone());
    println!("services made in {:?}", t0.elapsed());

    // the window the app would have: registers the power settings, forwards WM_POWERBROADCAST
    let class: Vec<u16> = "PixoPowerProbe\0".encode_utf16().collect();
    unsafe {
        let c = WNDCLASSW { style: 0, wndproc, cls_extra: 0, wnd_extra: 0, instance: 0, icon: 0, cursor: 0, background: 0, menu_name: std::ptr::null(), class_name: class.as_ptr() };
        RegisterClassW(&c);
        let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, -3 /* HWND_MESSAGE */, 0, 0, std::ptr::null());
        println!("power settings Windows sends on registering (window {hwnd:#x}):");
        for g in POWER_GUIDS.iter() {
            if RegisterPowerSettingNotification(hwnd, g, 0) == 0 {
                println!("  {g:?}: not registered");
            }
        }
    }
    let fg = unsafe { MonitorFromWindow(GetForegroundWindow(), 2) };
    mon.rescan(fg);
    s.power.set_active(true);
    radio.set_active(true);
    bt.set_active(true);
    devices.set_active(true);
    pump(Duration::from_millis(4000));

    println!("\n== power ==\n{:#?}", s.power.snapshot());
    println!("events: {:?}", s.power.take_events());
    println!("\n== laptop brightness ==\n{:?}", s.bri.snapshot());
    println!("\n== external monitor ==\n{:?}", mon.snapshot());
    println!("\n== radios ==\n{:#?}", radio.snapshot());
    println!("\n== privacy ==\n{:#?}", privacy.snapshot());
    println!("\n== focus ==\n{:?}", focus.snapshot());

    println!("\n== bluetooth ==");
    let b = bt.snapshot();
    println!("ready: {}; paired {} (connected {}); primary: {:?}", b.ready, b.paired.len(), b.connected.len(), b.primary.as_ref().map(|d| &d.name));
    for d in &b.paired {
        let t = Instant::now();
        let audio = d.container.is_some_and(|c| bluetooth::link::is_audio(&c));
        println!("  {:<30} {:<10} {:<22} connected={} le={} battery={:?} charging={} audio={} ({:?}) addr={:012X}", d.name, d.kind().label(), d.category, d.connected, d.low_energy, d.battery, d.charging, audio, t.elapsed(), d.address);
    }
    println!("events: {:?}", bt.take_events());

    println!("\n== wireless device batteries ==");
    println!("hub_available: {} ({})", hub_available(), hub::hub_path().display());
    if hub_available() {
        println!("(waiting for the hub's first run: 20 s to settle + its ~5 s)");
        pump(Duration::from_secs(30));
    }
    for d in devices.snapshot() {
        println!("  {:<30} {:<10} level={:?} charging={} {:?}", d.name, d.kind.label(), d.level, d.charging, d.state);
    }
    println!("with bluetooth: {:?}", devices::all_batteries(&devices.snapshot(), &bt.snapshot().connected).iter().map(|d| (d.name.clone(), d.level)).collect::<Vec<_>>());

    println!("\n== keep alive (read-only) ==");
    println!("test copy: {}; user_turned_off: {}", pixo_core::paths::is_test_copy(), keepalive::user_turned_off());
    keepalive::set_keep_awake(true);
    let held = keepalive::keep_awake();
    keepalive::set_keep_awake(false);
    println!("keep awake request: taken={held}, released={}", !keepalive::keep_awake());

    println!("\n== wifi (read-only) ==");
    let t = Instant::now();
    let nets = wifi::list();
    println!("list: {} networks in {:?}, needs_location={}", nets.len(), t.elapsed(), wifi::needs_location());
    for n in nets.iter().take(8) {
        println!("  {:<28} {:>3}% bars={} secured={} auth={} cipher={} connected={} saved={}", n.ssid, n.signal, n.bars(), n.secured, n.auth, n.cipher, n.connected, n.saved);
    }
    let saved = wifi::saved();
    println!("saved: {} profiles; connected: {:?}", saved.len(), saved.iter().find(|n| n.connected).map(|n| &n.ssid));
    let t = Instant::now();
    println!("current_name: {:?} ({:?}); link: {:?}", wifi::current_name(), t.elapsed(), wifi::link());

    println!("\n== setters, writing the value already there ==");
    let t = Instant::now();
    s.power.refresh();
    println!("power.refresh() took {:?}", t.elapsed());
    let before = s.power.snapshot().mode;
    let t = Instant::now();
    let shown = s.power.set_mode(before);
    let took = t.elapsed();
    pump(Duration::from_millis(400));
    println!("power mode {before:?} -> set_mode({before:?}) -> shown {shown:?} in {took:?}, Windows kept {:?}", s.power.snapshot().mode);
    let b = s.bri.snapshot();
    if b.supported {
        s.bri.set(b.level as i32);
        pump(Duration::from_millis(1200));
        println!("brightness {} -> set({}) -> {:?}; external change flagged: {}", b.level, b.level, s.bri.snapshot(), s.bri.take_external_change());
    }
    let m = mon.snapshot();
    if m.supported {
        mon.set(m.level as i32);
        pump(Duration::from_millis(600));
        mon.refresh(fg, false);
        pump(Duration::from_millis(600));
        println!("monitor {} -> set({}) -> {:?}", m.level, m.level, mon.snapshot());
    }
    pump(Duration::from_millis(300));
    println!("\nwakes so far: {}", wakes.load(Ordering::SeqCst));
}
