//! Short, dry interface sounds. A rounded pitch bend and a damped overtone
//! leave room for speech and don't build a reverb tail during rapid input.
use crate::synth::{Cue, RATE};
use std::f32::consts::TAU;

// Start time, duration in ms, start/end Hz and amplitude.
type Drop = (u32, u32, f32, f32, f32);

fn render(drops: &[Drop]) -> Vec<f32> {
    let samples = |ms: u32| (ms * RATE / 1000) as usize;
    let end = drops.iter().map(|d| d.0 + d.1).max().unwrap_or(0);
    let mut buf = vec![0.; samples(end)];
    for &(delay, ms, from, to, gain) in drops {
        let mut phase = 0.;
        let n = samples(ms);
        for (i, out) in buf[samples(delay)..].iter_mut().take(n).enumerate() {
            let t = i as f32 / (n - 1) as f32;
            let decay = (1. - t).powi(2);
            phase += TAU * (to + (from - to) * decay) / RATE as f32;
            let env = (i as f32 / samples(3) as f32).min(1.) * decay;
            *out += gain * env * (phase.sin() + 0.18 * decay * (phase * 2.06).sin());
        }
    }
    buf
}

pub fn tick(scroll: bool) -> Vec<f32> {
    if scroll {
        render(&[(0, 24, 490., 315., 0.063)])
    } else {
        render(&[(0, 32, 550., 740., 0.066)])
    }
}

pub fn effect(cue: Cue) -> Vec<f32> {
    use Cue::*;
    render(match cue {
        Tap => &[(0, 42, 690., 460., 0.073)],
        Press => &[(0, 76, 410., 710., 0.09)],
        Pick => &[(0, 56, 580., 980., 0.077)],
        Page => &[(0, 94, 370., 690., 0.065), (22, 75, 555., 890., 0.027)],
        Tab => &[(0, 46, 735., 980., 0.059)],
        Undo => &[(0, 82, 310., 580., 0.08), (48, 96, 560., 910., 0.072)],
        On => &[(0, 72, 455., 880., 0.09)],
        Off => &[(0, 72, 820., 390., 0.09)],
        Copy => &[(0, 38, 590., 770., 0.07), (31, 51, 780., 990., 0.063)],
        Pin => &[(0, 36, 930., 820., 0.064), (22, 72, 490., 410., 0.09)],
        Unpin => &[(0, 56, 490., 680., 0.08), (32, 50, 835., 980., 0.07)],
        Eat => &[(0, 103, 690., 190., 0.11), (67, 59, 330., 220., 0.06)],
        Clear => &[
            (0, 69, 850., 530., 0.081),
            (32, 73, 630., 370., 0.078),
            (72, 110, 460., 180., 0.085),
        ],
        Done => &[(0, 118, 620., 745., 0.10), (63, 165, 910., 1080., 0.09)],
        Oops => &[(0, 98, 445., 320., 0.10), (71, 110, 355., 245., 0.09)],
        Nothing => &[(0, 130, 544., 375., 0.07)],
        Snap => &[(0, 33, 1280., 510., 0.09), (34, 46, 710., 390., 0.08)],
        Timer => &[(0, 242, 760., 896., 0.15), (186, 360, 950., 1130., 0.14)],
        Love => &[(0, 114, 480., 590., 0.096), (91, 142, 540., 680., 0.081)],
        Spin => &[(0, 102, 520., 1090., 0.08), (61, 112, 1010., 550., 0.067)],
        Hush => &[(0, 155, 475., 215., 0.064)],
        Open => &[(0, 96, 485., 1070., 0.074)],
        Start => &[(0, 90, 610., 830., 0.094), (55, 99, 874., 1020., 0.074)],
        Pause => &[(0, 66, 660., 540., 0.078), (46, 62, 655., 535., 0.072)],
        Reset => &[(0, 118, 820., 290., 0.084), (87, 48, 540., 470., 0.068)],
        Scan => &[(0, 140, 440., 1310., 0.065)],
    })
}
