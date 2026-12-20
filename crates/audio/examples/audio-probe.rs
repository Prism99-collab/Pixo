//! Prints what pixo-audio sees on this PC: devices, volumes, the mixer, two seconds of levels.
//! Read-only. `--set-same` also runs each setter with the value Windows already has (nothing changes).
//! `--watch N` then stays N seconds printing every change (turn the volume, start a song, plug a headset).
//! `--default-same` re-selects the default devices (only when every role already points at them, and nothing plays).
//! `--mic-check live|replay MS` runs the mic check for MS milliseconds (it opens the microphone; live plays it to you).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pixo_audio::{Audio, MicCheck, Phase, Snapshot};

fn show(s: &Snapshot) {
    println!("ready {}  revs: volume {} output {} mic {}", s.ready, s.volume_rev, s.output_rev, s.mic_rev);
    println!("output: {:?} headphones={} volume={:.3} muted={} (has={})", s.output_name, s.output_is_headphones, s.volume, s.muted, s.has_output);
    println!("mic:    {:?} volume={:.3} muted={} (has={})", s.mic_name, s.mic_volume, s.mic_muted, s.has_mic);
    for (what, list) in [("outputs", &s.outputs), ("inputs", &s.inputs)] {
        println!("{what}:");
        for d in list {
            println!("  {} {:?} headphones={}  {}", if d.is_default { "*" } else { " " }, d.name, d.is_headphones, d.id);
        }
    }
    println!("mixer ({} apps):", s.apps.len());
    for a in &s.apps {
        println!("  {:<28} vol={:.2} muted={} active={} pid={} icon={:?}\n      key={}", a.name, a.volume, a.muted, a.active, a.pid, a.icon, a.key);
    }
    println!("recording: {:?}", s.recording);
    println!("playing:   {:?}", s.playing);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let wakes = Arc::new(AtomicU32::new(0));
    let w = wakes.clone();
    let started = Instant::now();
    let audio = Audio::new(Arc::new(move || {
        w.fetch_add(1, Ordering::Relaxed);
    }));
    println!("Audio::new took {:?}", started.elapsed());
    while !audio.snapshot().ready && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("ready after {:?}, {} wakes", started.elapsed(), wakes.load(Ordering::Relaxed));
    let snap = audio.snapshot();
    show(&snap);

    for id in ["Spotify.exe", "chrome", "MSEdge", "firefox", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"] {
        println!("find_app({id:?}) = {:?}", audio.find_app(id).map(|a| a.name));
    }

    println!("levels for 2 s (output L/R, mic, loudest app):");
    let (mut worst, mut reads) = (Duration::ZERO, 0u32);
    for i in 0..40 {
        let t = Instant::now();
        let out = audio.peaks();
        let mic = audio.mic_peak();
        let apps: Vec<(String, f32)> = snap.apps.iter().map(|a| (a.name.clone(), audio.app_peak(&a.key))).collect();
        worst = worst.max(t.elapsed());
        reads += 1;
        if i % 5 == 0 {
            let loud = apps.iter().cloned().fold((String::new(), 0f32), |m, a| if a.1 > m.1 { a } else { m });
            println!("  out={out:?} mic={mic:?} app={loud:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("slowest of {reads} level reads (all meters at once): {worst:?}");

    if args.iter().any(|a| a == "--set-same") {
        let before = wakes.load(Ordering::Relaxed);
        let s = audio.snapshot();
        if !s.muted {
            audio.set_volume(s.volume); // (while muted this would unmute: skipped)
        }
        audio.set_muted(s.muted);
        audio.set_mic_volume(s.mic_volume);
        audio.set_mic_muted(s.mic_muted);
        for a in &s.apps {
            audio.set_app_muted(&a.key, a.muted);
            if !a.muted {
                audio.set_app_volume(&a.key, a.volume);
            }
        }
        std::thread::sleep(Duration::from_millis(600));
        let t = audio.snapshot();
        println!(
            "set-same: volume {:.4} -> {:.4}, muted {} -> {}, mic {:.4} -> {:.4}, mic muted {} -> {}, apps same: {}, volume_rev {} -> {}, wakes +{}",
            s.volume,
            t.volume,
            s.muted,
            t.muted,
            s.mic_volume,
            t.mic_volume,
            s.mic_muted,
            t.mic_muted,
            s.apps == t.apps,
            s.volume_rev,
            t.volume_rev,
            wakes.load(Ordering::Relaxed) - before
        );
    }

    if let Some(n) = args.iter().position(|a| a == "--stress").and_then(|i| args.get(i + 1)).and_then(|n| n.parse::<u32>().ok()) {
        let t = Instant::now();
        for _ in 0..n {
            audio.reinit();
            for _ in 0..5 {
                let s = audio.snapshot();
                let _ = (audio.peaks(), audio.mic_peak(), s.apps.iter().map(|a| audio.app_peak(&a.key)).fold(0.0, f32::max));
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        let s = audio.snapshot();
        println!("stress: {n} reinits in {:?}: {} outputs, {} inputs, {} apps, peaks {:?}", t.elapsed(), s.outputs.len(), s.inputs.len(), s.apps.len(), audio.peaks());
    }

    if let Some(secs) = args.iter().position(|a| a == "--watch").and_then(|i| args.get(i + 1)).and_then(|n| n.parse::<u64>().ok()) {
        println!("watching for {secs} s...");
        let (mut seen, until) = (wakes.load(Ordering::Relaxed), Instant::now() + Duration::from_secs(secs));
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            let s = audio.snapshot();
            for a in s.apps.iter().filter(|a| a.active) {
                println!("    sounding: {} app_peak={:.5} output peaks={:?}", a.name, audio.app_peak(&a.key), audio.peaks());
            }
            let now = wakes.load(Ordering::Relaxed);
            if now != seen {
                seen = now;
                println!("--- wake {now}");
                show(&audio.snapshot());
            }
        }
    }

    if args.iter().any(|a| a == "--default-same") {
        let s = audio.snapshot();
        if !s.playing.is_empty() || !s.recording.is_empty() {
            println!("default-same: skipped, something is playing or recording");
        } else {
            for (what, capture, id) in [("output", false, &s.output_id), ("mic", true, &s.mic_id)] {
                if !id.is_empty() && roles_agree(capture, id) {
                    audio.set_default_device(id);
                    println!("default-same: {what} re-selected");
                } else {
                    println!("default-same: {what} skipped (its roles point at different devices)");
                }
            }
            std::thread::sleep(Duration::from_millis(1500));
            let t = audio.snapshot();
            println!(
                "default-same: output same={} mic same={} lists same={} output_rev {} -> {} mic_rev {} -> {}",
                s.output_id == t.output_id,
                s.mic_id == t.mic_id,
                s.outputs == t.outputs && s.inputs == t.inputs,
                s.output_rev,
                t.output_rev,
                s.mic_rev,
                t.mic_rev
            );
        }
    }

    if let Some(i) = args.iter().position(|a| a == "--mic-check") {
        let live = args.get(i + 1).is_some_and(|m| m == "live");
        let ms = args.get(i + 2).and_then(|n| n.parse::<u64>().ok()).unwrap_or(1000);
        let check = MicCheck::start(live, pixo_core::no_wake());
        let (t, mut last) = (Instant::now(), Phase::Starting);
        let (mut loudest, mut meter) = (0f32, 0f32);
        while t.elapsed() < Duration::from_secs(12) {
            std::thread::sleep(Duration::from_millis(50));
            let p = check.phase();
            if p != last {
                println!("mic check: {last:?} -> {p:?} at {:?}", t.elapsed());
                last = p;
            }
            loudest = loudest.max(check.level());
            meter = meter.max(audio.mic_peak().unwrap_or(0.0));
            if matches!(p, Phase::Done | Phase::Error) {
                break;
            }
            if t.elapsed() > Duration::from_millis(ms) {
                check.stop();
            }
        }
        println!("mic check ({}): loudest level {loudest:.4}, Windows' own mic meter meanwhile {meter:.4}, verdict {:?}", if live { "live" } else { "replay" }, check.verdict());
    }

    let t = Instant::now();
    let before = wakes.load(Ordering::Relaxed);
    audio.reinit();
    while wakes.load(Ordering::Relaxed) == before && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let s = audio.snapshot();
    println!("reinit: back after {:?}: {} outputs, {} inputs, {} apps, output {:?}", t.elapsed(), s.outputs.len(), s.inputs.len(), s.apps.len(), s.output_name);
    let t = Instant::now();
    drop(audio);
    println!("dropped in {:?}, {} wakes in all", t.elapsed(), wakes.load(Ordering::Relaxed));
}

/// Does every role (sounds, media, calls) already use this device? Then choosing it again changes nothing.
fn roles_agree(capture: bool, id: &str) -> bool {
    use windows::Win32::Media::Audio::{eCapture, eCommunications, eConsole, eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return false };
        [eConsole, eMultimedia, eCommunications].into_iter().all(|role| {
            let Ok(p) = en.GetDefaultAudioEndpoint(if capture { eCapture } else { eRender }, role).and_then(|d| d.GetId()) else { return false };
            let same = p.to_string().is_ok_and(|s| s == id);
            CoTaskMemFree(Some(p.0 as _));
            same
        })
    }
}
