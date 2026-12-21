//! Optional release notifications. Only the fixed GitHub release page opens,
//! and only after a user action. No installer runs in the background.
use pixo_core::settings::Settings;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub const RELEASE: &str = "https://github.com/Prism99-collab/Pixo/releases/latest";
type Version = [u32; 3];
fn installed() -> Version {
    [
        env!("CARGO_PKG_VERSION_MAJOR").parse::<u32>().unwrap(),
        env!("CARGO_PKG_VERSION_MINOR").parse::<u32>().unwrap(),
        env!("CARGO_PKG_VERSION_PATCH").parse::<u32>().unwrap(),
    ]
}

#[derive(Default)]
pub struct Updates {
    next: f64,
    running: Option<Receiver<Option<Version>>>,
    ready: Option<Version>,
}

impl Updates {
    pub fn poll(&mut self, s: &Settings, now: f64, quiet: bool) -> Option<String> {
        if !s.check_updates {
            *self = Self::default();
            return None;
        }
        if let Some(rx) = &self.running {
            let result = match rx.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
                Ok(v) => v,
            };
            self.running = None;
            self.next = now + if result.is_some() { 12. * 3600. } else { 3600. };
            self.ready = result.filter(|v| *v > installed());
        }
        if now >= self.next.max(45.) && !pixo_core::paths::is_test_copy() {
            self.next = now + 3600.;
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("release-check".into())
                .spawn(move || {
                    let _ = tx.send(pixo_page_settings::check_release());
                })
                .is_ok()
            {
                self.running = Some(rx);
            }
            return None;
        }
        if !quiet || !s.notification_alerts {
            return None;
        }
        let [a, b, c] = self.ready?;
        let v = format!("{a}.{b}.{c}");
        if s.update_notified.trim_start_matches('v') == v {
            self.ready = None;
            return None;
        }
        Some(v)
    }

    pub fn shown(&mut self, settings: &mut Settings, version: String) {
        self.ready = None;
        settings.update_notified = version;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_check_defers_deduplicates_and_respects_opt_out() {
        let mut s = Settings::default();
        let mut checks = Updates::default();
        for v in [
            None,
            Some(installed()),
            Some([999, 0, 0]),
            Some([999, 0, 0]),
        ] {
            let (tx, rx) = mpsc::channel();
            tx.send(v).unwrap();
            checks.running = Some(rx);
            assert!(checks.poll(&s, 2., false).is_none());
            let expected = v == Some([999, 0, 0]) && s.update_notified.is_empty();
            let found = checks.poll(&s, 5., true);
            assert_eq!(found.is_some(), expected);
            if let Some(version) = found {
                checks.shown(&mut s, version);
            }
            assert!(checks.ready.is_none());
        }
        s.check_updates = false;
        checks.ready = Some([999, 0, 1]);
        assert!(checks.poll(&s, 6., true).is_none());
        assert!(checks.ready.is_none());
    }
}
