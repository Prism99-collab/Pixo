//! What the notification listener does on this PC: access, live events, how many notifications wait per app, and
//! what the service makes of them in its first seconds. Prints names and counts only, never a notification's words.
//! Everything it writes goes to a folder of its own in the temp folder, deleted at the end.
//!
//! `cargo run -p pixo-notify --example notify-probe [seconds]`

use pixo_notify::notify::{probe, Notifications, NotifyEvent};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn main() {
    let data = std::env::temp_dir().join(format!("pixo-notify-probe-{}", std::process::id()));
    std::env::set_var("PIXO_DATA", &data);
    let seconds: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(6);

    let p = probe();
    println!("listener access:  {}", p.access);
    match &p.live_events {
        Ok(()) => println!("live events:      NotificationChanged registered"),
        Err(e) => println!("live events:      cannot be registered ({e})"),
    }
    let total: usize = p.per_app.iter().map(|a| a.1).sum();
    println!("waiting toasts:   {total} in {} apps, read in {} ms (again, words only: {} ms)", p.per_app.len(), p.read_ms, p.again_ms);
    for (app, count) in &p.per_app {
        println!("  {count:>4}  {app}");
    }

    let woke = Arc::new(AtomicUsize::new(0));
    let w = woke.clone();
    let service = Notifications::start(Arc::new(move || {
        w.fetch_add(1, Ordering::Relaxed);
    }));
    let (mut pops, mut kept, mut gone, mut calls) = (0, 0, 0, 0);
    for _ in 0..seconds * 4 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        for e in service.take_events() {
            match e {
                NotifyEvent::Pop(p) => {
                    pops += 1;
                    println!("  pop-up: {:?} from {}", p.kind, p.app);
                }
                NotifyEvent::Kept { app, reason, .. } => {
                    kept += 1;
                    println!("  kept:   {app} ({reason:?})");
                }
                NotifyEvent::Gone(_) => gone += 1,
                NotifyEvent::Call(_) => calls += 1,
            }
        }
    }
    println!("service status:   {} (available: {})", service.status(), service.available());
    println!("after {seconds} s:        {pops} pop-ups, {kept} kept, {gone} gone, {calls} call events, UI woken {} times", woke.load(Ordering::Relaxed));
    println!("history entries:  {}", service.history().recent().len());
    service.stop();
    let _ = std::fs::remove_dir_all(&data);
}
