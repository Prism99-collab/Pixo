//! Local, completed gaming sessions. Disk access runs on the library loader
//! and on a short-lived save worker, never on the foreground polling path.
use pixo_core::store::{self, SaveQueue};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

const FILE: &str = "gaming-sessions.json";
const PER_GAME: usize = 30;
const TOTAL: usize = 240;
pub const MAX_POINTS: usize = 120;
static REVISION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<Score>,
    pub id: String,
    pub name: String,
    /// UTC Unix seconds. Playtime excludes loss of focus and sleep.
    pub ended: u64,
    pub seconds: u64,
    pub fps: Option<f32>,
    /// Reciprocal of the mean interval of the slowest 1% of frames.
    pub low: Option<f32>,
    pub stutters: Option<u32>,
    /// Average loads (%) and network probe latency (ms).
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub ping: Option<f32>,
    /// Peak temperatures (°C) and memory use (%). System is an ACPI zone.
    pub system_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub ram: Option<f32>,
    pub vram: Option<f32>,
    pub points: Vec<Point>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    /// End of the sample window in foreground seconds.
    pub at: u64,
    pub fps: Option<f32>,
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub ping: Option<f32>,
    pub system_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub ram: Option<f32>,
    pub vram: Option<f32>,
}

/// Only final, personal score lines are recorded. No account or participant IDs.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Score {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub champion: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub won: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creeps: Option<u32>,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Counter {
    pub matches: u64,
    pub kills: u64,
    pub deaths: u64,
    pub assists: u64,
    pub best: u32,
    pub wins: u64,
    pub losses: u64,
}
impl Counter {
    fn add(&mut self, s: &Score) {
        match s.won {
            Some(true) => self.wins = self.wins.saturating_add(1),
            Some(false) => self.losses = self.losses.saturating_add(1),
            None => {}
        }
        self.matches = self.matches.saturating_add(1);
        self.kills = self.kills.saturating_add(s.kills.into());
        self.deaths = self.deaths.saturating_add(s.deaths.into());
        self.assists = self.assists.saturating_add(s.assists.into());
        self.best = self.best.max(s.kills);
    }
}
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}

/// Keep compact playtime counters when old chart samples age out. Assign
/// foreground time to the local day on which the session ended.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Book {
    pub sessions: Vec<Session>,
    pub totals: std::collections::HashMap<String, Playtime>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Playtime {
    pub count: u64,
    pub longest: u64,
    pub score: Counter,
    pub lifetime: u64,
    pub days: std::collections::BTreeMap<i64, u64>,
}
pub(crate) fn day(ended: u64) -> i64 {
    let local = pixo_core::time::local_from_unix(ended as i64);
    let (y, m, d) = (local.year as i64, local.month as i64, local.day as i64);
    let year = y - i64::from(m <= 2);
    let march = (m + 9) % 12;
    365 * year + year / 4 - year / 100 + year / 400 + (153 * march + 2) / 5 + d
}
impl Book {
    fn add(&mut self, s: Session) {
        let play = self.totals.entry(s.id.clone()).or_default();
        play.count = play.count.saturating_add(1);
        play.longest = play.longest.max(s.seconds);
        if let Some(score) = &s.score {
            play.score.add(score)
        }
        play.lifetime = play.lifetime.saturating_add(s.seconds);
        let bucket = play.days.entry(day(s.ended)).or_default();
        *bucket = bucket.saturating_add(s.seconds);
        while play.days.len() > 7 {
            play.days.pop_first();
        }
        self.sessions.push(s)
    }
}
pub(crate) fn book() -> Book {
    let mut book: Book = store::load(FILE).unwrap_or_default();
    trim(&mut book.sessions);
    book
}

fn trim(sessions: &mut Vec<Session>) {
    let mut counts = std::collections::HashMap::new();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.ended));
    sessions.retain_mut(|s| {
        if s.id.is_empty() || s.seconds == 0 {
            return false;
        }
        s.points.truncate(MAX_POINTS);
        let n = counts.entry(s.id.clone()).or_insert(0usize);
        *n += 1;
        *n <= PER_GAME
    });
    sessions.truncate(TOTAL);
}

/// The tracker owns a single queue. Pending jobs can coalesce, but all games
/// that exited in the meantime are written together, including on shutdown.
#[derive(Default)]
pub struct Writer {
    queue: SaveQueue,
    pending: Arc<Mutex<Vec<Change>>>,
}

/// All changes, including resets, use the same queue so an older queued
/// snapshot cannot restore data after the user cleared it.
pub struct Reset {
    pub id: String,
    pub scores_only: bool,
    pub reply: std::sync::mpsc::Sender<bool>,
    pub wake: pixo_core::Wake,
}
impl Reset {
    pub fn finish(self, ok: bool) {
        let _ = self.reply.send(ok);
        (self.wake)();
    }
}
enum Change {
    Save(Session),
    Clear(Reset),
}
impl Book {
    fn clear(&mut self, id: &str, scores_only: bool) {
        if scores_only {
            if let Some(play) = self.totals.get_mut(id) {
                play.score = Counter::default();
            }
            for s in &mut self.sessions {
                if s.id == id {
                    s.score = None
                }
            }
        } else {
            self.sessions.retain(|s| s.id != id);
            self.totals.remove(id);
        }
    }
}
impl Writer {
    pub fn push(&mut self, session: Session) {
        self.submit(Change::Save(session))
    }
    pub fn reset(&mut self, reset: Reset) {
        self.submit(Change::Clear(reset))
    }
    fn submit(&mut self, change: Change) {
        let shared = self.pending.clone();
        {
            let mut pending = shared.lock().unwrap_or_else(|e| e.into_inner());
            pending.push(change);
        }
        self.queue.replace_after(Duration::ZERO, move || {
            let batch = std::mem::take(&mut *shared.lock().unwrap_or_else(|e| e.into_inner()));
            if batch.is_empty() {
                return;
            }
            let mut book = book();
            let mut resets = Vec::new();
            let mut saves = Vec::new();
            for entry in batch {
                match entry {
                    Change::Save(session) => {
                        book.add(session.clone());
                        saves.push(Change::Save(session))
                    }
                    Change::Clear(reset) => {
                        book.clear(&reset.id, reset.scores_only);
                        resets.push(reset)
                    }
                }
            }
            trim(&mut book.sessions);
            let ok = if !resets.is_empty() {
                let path = pixo_core::paths::data(FILE);
                let saved = serde_json::to_vec(&book)
                    .is_ok_and(|json| store::write_bytes(&path, &json, false));
                if saved {
                    store::delete_backup(&path)
                }
                saved
            } else {
                store::save(FILE, &book)
            };
            if ok {
                REVISION.fetch_add(1, Ordering::Release);
            } else {
                let mut pending = shared.lock().unwrap_or_else(|e| e.into_inner());
                if saves.len() > TOTAL {
                    saves.drain(..saves.len() - TOTAL);
                }
                saves.append(&mut pending);
                *pending = saves;
                pixo_core::log!("gaming: couldn't save session history");
            }
            for reset in resets {
                reset.finish(ok)
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resets_are_per_game_and_scores_can_reset_independently() {
        let mut b = Book::default();
        for id in ["a", "a", "b"] {
            b.add(Session {
                id: id.into(),
                seconds: 90,
                score: Some(Score {
                    kills: 2,
                    deaths: 3,
                    assists: 4,
                    won: Some(true),
                    ..Default::default()
                }),
                ..Default::default()
            });
        }
        assert_eq!(b.totals["a"].score.kills, 4);
        assert_eq!(b.totals["a"].score.wins, 2);
        assert_eq!(b.totals["a"].count, 2);
        b.clear("a", true);
        assert_eq!(b.totals["a"].score.matches, 0);
        assert_eq!(b.totals["a"].score.wins, 0);
        assert_eq!(b.totals["a"].lifetime, 180);
        assert!(b.sessions[0].score.is_none());
        b.clear("a", false);
        assert!(!b.totals.contains_key("a"));
        assert_eq!(b.sessions.len(), 1);
        assert_eq!(b.totals["b"].score.assists, 4);
        assert_eq!(b.sessions[0].score.as_ref().unwrap().deaths, 3);
    }
    #[test]
    fn totals_survive_chart_retention() {
        let mut data = Book::default();
        for n in 0..48 {
            data.add(Session {
                id: "a".into(),
                seconds: 60,
                ended: 1750000000 + n * 86400,
                ..Default::default()
            })
        }
        trim(&mut data.sessions);
        assert_eq!(data.totals["a"].lifetime, 48 * 60);
        assert_eq!(data.totals["a"].days.len(), 7);
        assert_eq!(data.sessions.len(), PER_GAME);
    }
    #[test]
    fn retention_keeps_latest_per_game_and_caps_disk_use() {
        let mut sessions = (0..1000)
            .map(|ended| Session {
                id: format!("game-{}", ended % 10),
                seconds: 60,
                ended,
                ..Session::default()
            })
            .collect::<Vec<_>>();
        trim(&mut sessions);
        assert_eq!(sessions.len(), TOTAL);
        assert_eq!(sessions[0].ended, 999);
        sessions.iter_mut().for_each(|s| s.id = "same".into());
        trim(&mut sessions);
        assert_eq!(sessions.len(), PER_GAME);
        assert_eq!(sessions.last().unwrap().ended, 1000 - PER_GAME as u64);
    }

    #[test]
    fn unavailable_metrics_round_trip_independently_of_real_zeroes() {
        let session = Session {
            gpu: Some(0.),
            ..Session::default()
        };
        let decoded: Session =
            serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
        assert_eq!(decoded.gpu, Some(0.));
        assert_eq!(decoded.stutters, None);
        assert_eq!(decoded.fps, None);
    }
}
