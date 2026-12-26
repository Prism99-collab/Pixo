//! Stereo DSP. Coefficients change once per control edit, never per sample.
use pixo_core::settings::AudioFx;
use std::f32::consts::TAU;
pub const HZ: [f32; 10] = [
    31., 63., 125., 250., 500., 1000., 2000., 4000., 8000., 16000.,
];
pub const PRESETS: [(&str, [i8; 10]); 10] = [
    ("Flat", [0; 10]),
    ("Music", [2, 3, 2, 0, -1, 0, 1, 2, 2, 1]),
    ("Deep bass", [5, 6, 4, 1, -1, 0, 0, 1, 1, 0]),
    ("Gaming", [-2, -2, -1, 0, 1, 2, 4, 3, 1, 0]),
    ("Cinema", [4, 4, 2, -1, -1, 1, 2, 2, 1, 2]),
    ("Dialogue", [-5, -4, -2, 0, 1, 3, 4, 2, 0, -1]),
    ("Podcasts", [-6, -3, 0, 2, 0, 1, 2, 1, -1, -3]),
    ("Night", [-6, -4, -2, 0, 1, 2, 2, 0, -2, -4]),
    ("Acoustic", [0, 1, 2, 1, 0, 1, 2, 1, 3, 2]),
    ("Soft treble", [1, 1, 0, 0, 0, 0, -1, -2, -4, -5]),
];
pub fn normalize(f: &mut AudioFx) {
    for b in &mut f.bands {
        *b = (*b).clamp(-12, 12)
    }
    for (v, cap) in f.effects.iter_mut().zip([100, 24, 36, 12, 100, 100]) {
        *v = (*v).clamp(0, cap);
    }
    f.bass = f.bass.clamp(0, 12);
    f.treble = f.treble.clamp(-12, 12);
    f.pitch = f.pitch.clamp(-12, 12);
    f.gain = f.gain.clamp(-18, 6);
    f.balance = f.balance.clamp(-100, 100);
    f.width_delta = f.width_delta.clamp(-100, 100);
}
pub fn trim(f: AudioFx) -> f32 {
    let peak = (*f.bands.iter().max().unwrap()).max(0) as f32;
    let width = 1. + f.width_delta.max(0) as f32 / 100.;
    f.gain as f32
        - if f.manual_gain {
            0.
        } else {
            peak * 1.4 + f.treble.max(0) as f32 + 20. * width.log10()
        }
}
use super::engine::{Band, Effect, EffectKind, Engine, Settings, Shape};
pub struct Rack {
    target: AudioFx,
    active: [bool; 7],
    engine: Engine,
    settings: Settings,
    delay: Vec<[f32; 2]>,
    pos: usize,
    phase: f32,
    step: f32,
    shift: f32,
}
impl Rack {
    pub fn new(rate: u32, fx: AudioFx) -> Self {
        let mut rack = Self {
            target: fx,
            active: [false; 7],
            engine: Engine::new(),
            settings: Settings {
                bands: Vec::with_capacity(10),
                effects: Vec::with_capacity(7),
                ..Default::default()
            },
            delay: vec![[0.; 2]; rate as usize / 20 + 4],
            pos: 0,
            phase: 0.,
            step: 0.,
            shift: 0.,
        };
        rack.set(fx);
        rack
    }
    pub fn set(&mut self, mut f: AudioFx) {
        normalize(&mut f);
        self.target = f;
        if f.pitch != 0 {
            self.step = (1. - 2f32.powf(f.pitch as f32 / 12.)) / (self.delay.len() - 4) as f32;
        }
        let s = &mut self.settings;
        s.bands.clear();
        s.bands.extend(HZ.iter().enumerate().map(|(i, hz)| Band {
            id: i as u32 + 1,
            shape: Shape::Bell,
            hz: *hz as f64,
            gain: f.bands[i] as f64,
            q: 1.41,
            enabled: true,
        }));
        s.pre_gain = trim(f).max(-24.);
        s.pan = f.balance as f32;
        s.bass = f.bass as f32;
        s.treble = f.treble as f32;
        let [space, warm, compress, pulse, low, high] = f.effects.map(f32::from);
        s.effects.clear();
        for (i, (kind, value, amount)) in [
            (
                EffectKind::StereoWidth,
                f.width_delta as f32,
                100. + f.width_delta as f32,
            ),
            (EffectKind::SpatialExpander, space, space),
            (EffectKind::Saturation, warm, warm),
            (EffectKind::Compressor, compress, -compress),
            (EffectKind::Tremolo, pulse, pulse),
            (EffectKind::LowCut, low, 20. + low * 2.),
            (EffectKind::HighCut, high, 20000. - high * 175.),
        ]
        .into_iter()
        .enumerate()
        {
            let was_live = self.active[i];
            self.active[i] = value != 0.;
            if !self.active[i] && !was_live {
                continue;
            }
            s.effects.push(Effect {
                id: i as u32 + 1,
                kind,
                amount,
                enabled: self.active[i],
                compressor: Default::default(),
                saturation: Default::default(),
                spatial: Default::default(),
            });
        }
        s.bypass = f.bypass;
        self.engine.configure(s);
    }
    fn tap(&self, p: f32) -> [f32; 2] {
        let n = self.delay.len();
        let lag = p * (n - 4) as f32 + 1.;
        let i = (self.pos + n - lag as usize) % n;
        let a = self.delay[i];
        let b = self.delay[(i + n - 1) % n];
        std::array::from_fn(|k| a[k] + lag.fract() * (b[k] - a[k]))
    }
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let x = x.map(|s| if s.is_finite() { s.clamp(-8., 8.) } else { 0. });
        let mut y = x;
        self.shift +=
            ((self.target.pitch != 0 && !self.target.bypass) as u8 as f32 - self.shift) * 0.004;
        self.delay[self.pos] = x;
        if self.shift > 0.0001 {
            // Two overlapping moving delay taps. Share phase to preserve the stereo image.
            self.phase = (self.phase + self.step).rem_euclid(1.);
            let a = self.tap(self.phase);
            let b = self.tap((self.phase + 0.5).fract());
            let w = 0.5 - 0.5 * (TAU * self.phase).cos();
            for k in 0..2 {
                y[k] += self.shift * (a[k] * w + b[k] * (1. - w) - x[k]);
            }
        }
        self.pos = (self.pos + 1) % self.delay.len();
        self.engine.process(y)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flat_and_bypass() {
        let mut d = Rack::new(48000, AudioFx::default());
        for _ in 0..5000 {
            d.process([0.25, -0.5]);
        }
        assert!((d.process([0.25, -0.5])[0] - 0.25).abs() < 0.001);
        d.set(AudioFx {
            bypass: true,
            bands: [12; 10],
            ..Default::default()
        });
        for _ in 0..10000 {
            d.process([0.3, 0.]);
        }
        assert!((d.process([0.3, 0.])[0] - 0.3).abs() < 0.001);
    }
    #[test]
    fn pitch_doubles_frequency() {
        let mut d = Rack::new(
            48000,
            AudioFx {
                pitch: 12,
                ..Default::default()
            },
        );
        let mut count = 0;
        let mut last = 0.;
        for i in 0..48000 {
            let v = d.process([(TAU * 400. * i as f32 / 48000.).sin() * 0.1, 0.])[0];
            if i >= 24000 && last <= 0. && v > 0. {
                count += 1;
            }
            last = v;
        }
        assert!((398..=402).contains(&count), "{count}");
    }
    #[test]
    fn all_presets_bounded() {
        for (_, bands) in PRESETS {
            let mut d = Rack::new(
                48000,
                AudioFx {
                    bands,
                    gain: 6,
                    manual_gain: true,
                    width_delta: 100,
                    effects: [100, 24, 36, 12, 100, 100],
                    ..Default::default()
                },
            );
            for i in 0..12000 {
                let x = (i as f32 * 0.015).sin();
                assert!(d.process([x, -x]).iter().all(|s| s.abs() <= 1.));
            }
        }
    }

    #[test]
    fn every_control_changes_stereo_samples_when_engaged_live() {
        let flat = AudioFx::default();
        let mut rack = Rack::new(48000, flat);
        let input = |i: usize| {
            let t = TAU * i as f32 / 48000.;
            let x = 0.16 * (67. * t).sin() + 0.12 * (987. * t).sin();
            [
                x + 0.07 * (12345. * t).sin(),
                x * 0.4 + 0.12 * (3500. * t).sin(),
            ]
        };
        let reference: Vec<_> = (0..32000).map(|i| rack.process(input(i))).collect();
        for i in 0..22 {
            let mut fx = flat;
            match i {
                0..=9 => fx.bands[i] = -10,
                10 => fx.bass = 9,
                11 => fx.treble = 8,
                12 => fx.pitch = 5,
                13 => fx.gain = -10,
                14 => fx.balance = 80,
                15 => fx.width_delta = -90,
                _ => fx.effects[i - 16] = [90, 18, 30, 6, 80, 95][i - 16],
            }
            let mut rack = Rack::new(48000, flat);
            let mut diff = 0.;
            for (j, target) in reference.iter().enumerate() {
                if j == 4000 {
                    rack.set(fx);
                }
                let out = rack.process(input(j));
                assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.));
                if j > 16000 {
                    diff += (out[0] - target[0]).abs() + (out[1] - target[1]).abs();
                }
            }
            assert!(diff > 0.1, "control {i} unchanged: {diff}");
        }
    }
}
