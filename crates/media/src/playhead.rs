//! A visual clock only. Lyrics, seeks, and sleep timers still use the player clock.
use crate::Snapshot;

#[derive(Default)]
pub struct Playhead {
    last: Option<(Option<u32>, u64, f64, f64, f64)>,
}

impl Playhead {
    pub fn fraction(&mut self, track: &Snapshot, seconds: f64, now: f64) -> f32 {
        let total = track.duration.as_secs_f64();
        let rate = speed(track.rate);
        let mut shown = seconds;
        if track.playing && track.position_at.is_some() && seconds > 0. && seconds < total {
            if let Some((player, song, at, old, previous_rate)) = self.last {
                let dt = now - at;
                let expected = old + dt * rate;
                let error = seconds - expected;
                // Media apps often round their periodic updates. Correct small
                // differences gradually, but follow seeks and new tracks at once.
                if player == track.current
                    && song == track.track_serial
                    && previous_rate == rate
                    && (0.0..=1.1).contains(&dt)
                    && error.abs() < 0.85
                {
                    let limit = dt * rate * 0.45;
                    shown = expected + error.clamp(-limit, limit);
                }
            }
            self.last = Some((track.current, track.track_serial, now, shown, rate));
        } else {
            self.last = None;
        }
        if total > 0. {
            (shown / total).clamp(0., 1.) as f32
        } else {
            0.
        }
    }
}

fn speed(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0. {
        rate.min(16.)
    } else {
        1.
    }
}

/// Sub-pixel travel per frame. Long tracks need very few redraws.
/// The caller only schedules while a visible line is actually advancing.
pub fn line_delay(width_px: f32, duration: f64, rate: f64, reduced: bool) -> f64 {
    let velocity = width_px as f64 * speed(rate) / duration;
    if reduced {
        (0.25 / velocity).clamp(0.1, 1.)
    } else {
        (0.065 / velocity).clamp(1. / 30., 0.75)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn time_updates_follow_seeks_but_ignore_subsecond_jitter() {
        let mut track = Snapshot {
            playing: true,
            position_at: Some(Instant::now()),
            duration: Duration::from_secs(100),
            rate: 1.,
            ..Default::default()
        };
        let mut head = Playhead::default();
        let first = head.fraction(&track, 10., 0.);
        let next = head.fraction(&track, 9.8, 0.05);
        assert!(next > first && next < 0.101);
        assert_eq!(head.fraction(&track, 44., 0.1), 0.44);
        assert_eq!(head.fraction(&track, 8., 0.15), 0.08);
        track.track_serial += 1;
        assert_eq!(head.fraction(&track, 7.6, 0.2), 0.076);
        track.playing = false;
        assert_eq!(head.fraction(&track, 7.5, 0.25), 0.075);
        assert!(head.last.is_none());
    }
    #[test]
    fn line_cadence_scales_with_distance_per_second() {
        let dt = line_delay(230., 180., 1., false);
        assert!(dt * 230. / 180. < 0.07);
        assert!(line_delay(230., 180., 1., true) > dt);
        assert!(line_delay(230., 3600., 1., false) > 0.5);
        assert_eq!(line_delay(230., 4., 2., false), 1. / 30.);
    }
}
