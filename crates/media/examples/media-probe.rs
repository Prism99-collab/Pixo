//! Prints what's playing on this PC for a few seconds, as the notch would see it. Read-only: nothing is played,
//! paused or skipped.
//!
//!   cargo run -p pixo-media --example media-probe -- [seconds] [--listen] [--ask]
//!
//! `--listen`: also hears the PC's sound for 4 s (never the mic; nothing leaves the PC) and says how loud it was.
//! `--ask`: also asks the song service about a made-up chord, to see that it answers.

use pixo_media::{songid, Media, Snapshot, WebLink};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn mmss(d: Duration) -> String {
    format!("{}:{:02}.{}", d.as_secs() / 60, d.as_secs() % 60, d.subsec_millis() / 100)
}

fn show(s: &Snapshot, t0: Instant) {
    println!("── +{:.2}s  ready={} players={} track#{}", t0.elapsed().as_secs_f64(), s.ready, s.players.len(), s.track_serial);
    for p in &s.players {
        println!(
            "   {} #{} {:<14} exe={:<12} {} {:?} by {:?}  art={} {:?} crop={:?}  id={:?}",
            if Some(p.id) == s.current { "▶" } else { " " },
            p.id,
            p.app_name,
            p.exe,
            if p.playing { "playing" } else { "paused " },
            p.title,
            p.artist,
            p.art.as_ref().map_or("none".to_string(), |a| format!("{}B {}x{}", a.len(), p.art_info.width, p.art_info.height)),
            p.art_info.accent,
            p.art_info.crop,
            p.app_id,
        );
    }
    if s.has_session() {
        println!(
            "   front: {:?} by {:?} album {:?} | {} / {} x{} timeline={} | seek={} next={} prev={} shuffle={:?}/{} repeat={:?}/{} | accents {:?} {:?} art#{}",
            s.title,
            s.artist,
            s.album,
            mmss(s.position_now()),
            mmss(s.duration),
            s.rate,
            s.has_timeline,
            s.can_seek,
            s.can_next,
            s.can_previous,
            s.shuffle,
            s.can_shuffle,
            s.repeat,
            s.can_repeat,
            s.art_info.accent,
            s.art_info.accent2,
            s.art_serial,
        );
    } else {
        println!("   nothing has a media session open");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds = args.iter().find_map(|a| a.parse::<u64>().ok()).unwrap_or(6);
    let (tx, rx) = mpsc::channel();
    let wake_tx = tx.clone();
    let link = WebLink::start(Arc::new(move || {
        let _ = tx.send("browser link");
    }));
    let media = Media::start(
        Arc::new(move || {
            let _ = wake_tx.send("media");
        }),
        Some(link.clone()),
    );
    let t0 = Instant::now();
    let until = t0 + Duration::from_secs(seconds);
    let mut wakes = 0;
    while Instant::now() < until {
        // woken by the service, or once a second to show the position counting on its own
        match rx.recv_timeout(Duration::from_secs(1).min(until - Instant::now())) {
            Ok(who) => {
                wakes += 1;
                println!("(woken by {who})");
                show(&media.snapshot(), t0);
            }
            Err(_) => println!("   … {} (no wake: counted here)", mmss(media.position_now())),
        }
    }
    println!("{wakes} wakes in {seconds} s");
    println!("browser link: listening={} connected={:?} tabs={}", link.listening(), link.connected(), link.tabs().len());
    if args.iter().any(|a| a == "--listen") {
        match songid::listen_check(4000) {
            Ok((secs, peak, sig)) => println!("heard the PC: {secs:.2} s of sound, peak {peak:.4}, fingerprint {sig} bytes"),
            Err(e) => println!("couldn't hear the PC: {e}"),
        }
    }
    if args.iter().any(|a| a == "--ask") {
        println!("song service: {:?}", songid::ask_check());
    }
}
