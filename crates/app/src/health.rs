//! Share the page's monitor with the closed notch. Feed each sensor reading once.
use crate::services::Services;
use pixo_core::{settings::Settings, time::tick_ms};
use pixo_hw::{
    strain::{self, Context, Lines, Reading, StrainLog, StrainWatch},
    Level,
};
use pixo_kit::Cmd;
use std::sync::{Arc, Mutex};

pub struct Health {
    incidents: Option<pixo_hw::incidents::Recorder>,
    seq: u64,
    sensors: u64,
    watch: StrainWatch,
    log: Arc<Mutex<StrainLog>>,
    lines: Lines,
}
impl Health {
    pub fn new(log: Arc<Mutex<StrainLog>>) -> Self {
        Self {
            incidents: None,
            seq: 0,
            sensors: 0,
            watch: StrainWatch::new(),
            log,
            lines: Lines::default(),
        }
    }
    pub fn on_resume(&mut self, svc: &Services) {
        self.watch.reset();
        svc.hw.track_apps(false);
    }
    pub fn configure(&mut self, svc: &Services, s: &Settings, visible: bool) {
        let lines = if s.strain_warnings {
            Lines {
                cpu: s.strain_cpu.then_some(s.strain_cpu_line),
                gpu: s.strain_gpu.then_some(s.strain_gpu_line),
                ram: s.strain_ram.then_some(s.strain_ram_line),
                gpu_temp: s.strain_gpu_temp.then_some(s.strain_gpu_temp_line),
                zone_temp: s.strain_cpu_temp.then_some(s.strain_cpu_temp_line),
            }
        } else {
            Lines::default()
        };
        if lines != self.lines {
            self.watch.reset();
            svc.hw.track_apps(false);
            self.lines = lines;
        }
        let listen = s.windows_incidents && !pixo_core::paths::is_test_copy()
            && !s.hidden_pages.contains(&(pixo_kit::pages::HARDWARE as i32));
        if listen && self.incidents.is_none() {
            self.incidents = pixo_hw::incidents::Recorder::start(self.log.clone());
        } else if !listen {
            self.incidents = None;
        }
        // Keep lightweight chart history while the Hardware page is enabled.
        let need = !s.hidden_pages.contains(&(pixo_kit::pages::HARDWARE as i32))
            || lines != Lines::default() || s.closed_parts.iter().any(|p| p == "cpu");
        svc.hw.set_level(if visible {
            Level::Full
        } else if need {
            Level::Light
        } else {
            Level::Off
        });
    }
    pub fn update(&mut self, svc: &Services) -> Option<Cmd> {
        if self.lines == Lines::default() && self.incidents.is_none() {
            return None;
        }
        let s = svc.hw.snapshot_after(self.seq)?;
        self.seq = s.seq;
        if s.level == Level::Off { return None; }
        if let Some(recorder) = &self.incidents {
            if let Some(reading) = Reading::from(&s) {
                recorder.push(reading.sample(s.sampled_at));
            }
        }
        if self.lines == Lines::default() || self.sensors == s.sensors_seq {
            return None;
        }
        self.sensors = s.sensors_seq;
        let Some(reading) = Reading::from(&s) else {
            self.watch.reset();
            svc.hw.track_apps(false);
            return None;
        };
        let warning = self.watch.feed_at(&reading, &self.lines, tick_ms(), s.sampled_at);
        svc.hw.track_apps(self.watch.any_over());
        let w = warning?;
        let power = svc.power.snapshot();
        let ctx = Context {
            foreground: None,
            plugged_in: Some(power.plugged_in),
            battery_percent: power.has_battery.then_some(power.percent.into()),
            power_mode: format!("{:?}", power.mode),
        };
        let event = strain::event(&w, &self.watch, &s.apps, ctx);
        // Preserve event order relative to Clear. StrainLog queues disk writes itself.
        self.log.lock().unwrap_or_else(|e| e.into_inner()).add(event);
        Some(Cmd::Notice {
            glyph: "\u{E7BA}".into(),
            title: format!("{}  {:.0}{}", w.name, w.value, w.unit),
            sub: format!("Limit {:.0}{} · {}s", w.line, w.unit, w.seconds),
        })
    }
}
