//! Every sound rendered into memory (no device): its length and peak, as heard on a 48 kHz output.
//!
//!   cargo run -p pixo-sound --example sound-probe              the table (add a rate: `-- 44100`)
//!   cargo run -p pixo-sound --example sound-probe -- --open    opens the device in silence, shows it close again by itself
//!   cargo run -p pixo-sound --example sound-probe -- --play    one short, quiet tap through the speakers, once

use pixo_sound::probe::{render_all, set_keep, status};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if has("--open") || has("--play") {
        set_keep(Duration::from_millis(700));
        pixo_sound::configure(pixo_sound::SoundConfig { ui_volume: 40, ..Default::default() });
        let began = Instant::now();
        pixo_sound::wake();
        while !status().contains("open at") && began.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(2));
        }
        println!("{:>5} ms  {}", began.elapsed().as_millis(), status());
        if has("--play") {
            pixo_sound::play("Tap");
            std::thread::sleep(Duration::from_millis(300));
            println!("{:>5} ms  {}", began.elapsed().as_millis(), status());
        }
        std::thread::sleep(Duration::from_millis(1200));
        println!("{:>5} ms  {}", began.elapsed().as_millis(), status());
        return;
    }

    let rate = args.iter().find_map(|a| a.parse().ok()).unwrap_or(48_000);
    let began = Instant::now();
    let all = render_all(rate);
    println!("{:<28} {:<18} {:>7} {:>7}", "sound", "from", "secs", "peak");
    let mut bad = 0;
    for r in &all {
        let odd = !r.finite || r.peak <= 0.0 || r.peak > 1.0;
        bad += odd as u32;
        println!("{:<28} {:<18} {:>7.3} {:>7.3}{}", r.name, r.from, r.secs, r.peak, if odd { "  <-- odd" } else { "" });
    }
    println!("{} sounds at {rate} Hz in {} ms, {bad} odd", all.len(), began.elapsed().as_millis());
    if bad > 0 {
        std::process::exit(1);
    }
}
