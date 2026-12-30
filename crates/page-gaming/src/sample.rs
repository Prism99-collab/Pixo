//! Fictional data for the offline screenshot renderer.
use super::*;
impl GamingPage {
    pub fn sample(mode: &str) -> Self {
        let mut db = Library::default();
        for (i, name) in [
            "Orbital Drift",
            "Lunar Rally",
            "Wildwood",
            "Northstar",
            "Solar Run",
            "Cadence",
            "Nocturne",
            "Redline",
            "Blue Hour",
        ]
        .iter()
        .enumerate()
        {
            db.games.push(Game{id:name.to_string(),name:name.to_string(),store:"Steam".into(),launch:"demo".into(),installed:true,bytes:Some(47_200_000_000),description:"Race across abandoned space stations, master magnetic turns and chase your best lap through the asteroid belt.".into(),..Default::default()});
            if i == 2 {
                db.pinned.insert(name.to_string());
            }
        }
        let league = matches!(mode, "gaming-recap" | "gaming-matches");
        if league {
            db.games[0].name = "League of Legends".into();
            db.league_tracking.insert(db.games[0].id.clone());
        }
        let g = &db.games[0];
        db.pinned.insert(g.id.clone());
        let mut s = Session {
            id: g.id.clone(),
            name: g.name.clone(),
            ended: pixo_core::time::now_unix() as u64,
            seconds: 2300,
            fps: Some(128.),
            low: Some(92.),
            gpu_temp: Some(69.),
            stutters: Some(3),
            ..Default::default()
        };
        for i in 0..=100u64 {
            s.points.push(history::Point {
                at: i * 23,
                fps: Some(
                    123. + (i as f32 * 0.45).sin() * 11. + (i * 31 % 17) as f32
                        - if i % 27 == 16 { 46. } else { 0. },
                ),
                ..Default::default()
            })
        }
        let mut prev = s.clone();
        prev.ended -= 86400;
        prev.seconds = 1605;
        prev.fps = Some(119.);
        let mut sessions = vec![s, prev];
        if league {
            let mut third = sessions[1].clone();
            third.ended -= 86400;
            third.seconds = 1973;
            third.fps = Some(132.);
            sessions.push(third);
            for (s, (name, won, k, d, a, cs)) in sessions.iter_mut().zip([
                ("Ahri", true, 12, 3, 9, 216),
                ("Ashe", false, 5, 7, 11, 187),
                ("Lux", true, 7, 2, 14, 98),
            ]) {
                s.score = Some(history::Score {
                    champion: Some(name.into()),
                    won: Some(won),
                    kills: k,
                    deaths: d,
                    assists: a,
                    creeps: Some(cs),
                });
            }
        }
        let view = match mode {
            "gaming-matches" => View::Matches,
            "gaming-awards" => View::Awards,
            "gaming-detail" => View::Details,
            "gaming-stats" => View::Stats,
            "gaming-profile" => View::Profile,
            "gaming-recap" => View::Recap,
            _ => View::Library,
        };
        let mut recap = recap::State::default();
        if mode == "gaming-awards" {
            recap.awards = Some(Ok(library::awards::Awards {
                source: "SuccessStory",
                unlocked: 16,
                total: 32,
                highlights: [
                    ("Perfect landing", "2026-12-18"),
                    ("Orbital speed", "2026-12-10"),
                    ("Last lap", "2026-11-02"),
                ]
                .map(|(a, b)| (a.into(), b.into()))
                .into(),
                stats: [
                    ("Races finished", "45"),
                    ("Podiums", "21"),
                    ("Clean laps", "35"),
                ]
                .map(|(a, b)| (a.into(), b.into()))
                .into(),
            }));
        }
        Self {
            recap,
            demo: true,
            totals: if !league {
                Default::default()
            } else {
                HashMap::from([(
                    g.id.clone(),
                    history::Playtime {
                        count: 12,
                        longest: 2962,
                        lifetime: 26490,
                        score: history::Counter {
                            matches: 10,
                            kills: 72,
                            deaths: 36,
                            assists: 97,
                            best: 16,
                            wins: 6,
                            losses: 4,
                        },
                        ..Default::default()
                    },
                )])
            },
            refilter: true,
            selected: g.id.clone(),
            view,
            db: Arc::new(db),
            sessions,
            ..Default::default()
        }
    }
}
