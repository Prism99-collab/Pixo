//! App commands never need the file index, file metadata, or Windows Search.
use super::{lock, Kind, SearchEngine};
use crate::{fold::fold, launcher};

fn category(q: &str) -> &'static [&'static str] {
    match q {
        "browser" | "web browser" | "navigateur" => &[
            "chrome",
            "firefox",
            "brave",
            "edge",
            "opera",
            "vivaldi",
            "zen browser",
            "arc",
        ],
        "editor" | "code editor" | "ide" => &[
            "visual studio",
            "cursor",
            "sublime text",
            "notepad++",
            "zed",
            "pycharm",
            "intellij",
            "webstorm",
        ],
        "music player" | "music app" => &[
            "spotify",
            "apple music",
            "deezer",
            "tidal",
            "musicbee",
            "foobar2000",
        ],
        "video editor" => &[
            "premiere pro",
            "capcut",
            "davinci resolve",
            "clipchamp",
            "vegas pro",
        ],
        "photo editor" => &["photoshop", "gimp", "paint", "affinity photo", "lightroom"],
        "messenger app" | "chat app" => &[
            "discord", "whatsapp", "slack", "telegram", "teams", "signal",
        ],
        _ => &[],
    }
}

impl SearchEngine {
    pub fn apps_loading(&self) -> bool {
        self.inner.index.loading_apps()
    }

    /// Registered apps come first. A desktop shortcut is a selectable fallback,
    /// never a reason to execute an unreviewed shortcut.
    pub fn app_candidates(&self, query: &str) -> Vec<(String, String)> {
        let q = fold(query.trim());
        if q.is_empty() || q.len() > 256 {
            return vec![];
        }
        let index = &self.inner.index;
        let apps = index.entries();
        // Exact matches bypass fuzzy scoring, but retain collisions for review.
        let exact: Vec<_> = apps
            .iter()
            .filter(|e| e.kind == Kind::App && e.name.eq_ignore_ascii_case(query))
            .take(12)
            .map(|e| (e.name.clone(), e.target.clone()))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        let desktop = index.desktop_apps();
        let learn = lock(&self.inner.options).learn;
        let terms = category(&q);
        let mut hits = Vec::new();
        for (e, link) in apps
            .iter()
            .map(|e| (e, false))
            .chain(desktop.iter().map(|e| (e, true)))
        {
            if e.kind != Kind::App {
                continue;
            }
            let exact = e.name.eq_ignore_ascii_case(query);
            let mut score = if exact {
                3000.
            } else if !terms.is_empty() {
                if !terms.iter().any(|term| {
                    e.key.match_indices(term).any(|(i, _)| {
                        !e.key[..i].ends_with(char::is_alphanumeric)
                            && !e.key[i + term.len()..].starts_with(char::is_alphanumeric)
                    })
                }) {
                    continue;
                }
                700.
            } else {
                launcher::score(&q, e)
            };
            if score == 0. {
                continue;
            }
            if learn {
                score += index.habit(e).min(95.) + index.pick_boost(query, e);
            }
            if link {
                score -= 10.;
            }
            hits.push((e, score, link));
        }
        hits.sort_unstable_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then(a.0.key.cmp(&b.0.key))
                .then(a.0.target.cmp(&b.0.target))
        });
        let mut results: Vec<(String, String)> = Vec::new();
        for (e, _, link) in hits {
            if link
                && apps
                    .iter()
                    .any(|registered| registered.kind == Kind::App && registered.key == e.key)
            {
                continue;
            }
            if results
                .iter()
                .any(|(_, path)| path.eq_ignore_ascii_case(&e.target))
            {
                continue;
            }
            results.push((e.name.clone(), e.target.clone()));
            if results.len() == 12 {
                break;
            }
        }
        results
    }

    /// Local ranking only. A learned association can never grant launch permission.
    pub fn remember_app_pick(&self, query: &str, target: &str) {
        if !lock(&self.inner.options).learn
            || query.is_empty()
            || query.chars().count() > 48
            || !query
                .chars()
                .all(|c| c.is_alphanumeric() || " +.-".contains(c))
        {
            return;
        }
        let index = &self.inner.index;
        let apps = index.entries();
        let desktop = index.desktop_apps();
        if let Some(e) = apps
            .iter()
            .chain(desktop.iter())
            .find(|e| e.kind == Kind::App && e.target == target)
        {
            index.picked(query, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::Entry;
    use crate::{file_index::FileIndex, launcher::LauncherIndex};
    fn fixture() -> SearchEngine {
        let mut entries = vec![Entry::new("Chrome", "fake", Kind::File, None)];
        for name in [
            "Google Chrome",
            "Microsoft Edge",
            "Edgeworth",
            "Discord",
            "Photos",
            "Spotify",
            "Firefox",
        ] {
            entries.push(Entry::new(
                name,
                format!("shell:AppsFolder\\{name}"),
                Kind::App,
                None,
            ));
        }
        SearchEngine::new(
            LauncherIndex::for_test(entries),
            FileIndex::new(),
            pixo_core::no_wake(),
        )
    }
    #[test]
    fn app_only_search_ignores_files_and_recognizes_roles() {
        let e = fixture();
        assert_eq!(e.app_candidates("Photos")[0].0, "Photos");
        assert_eq!(e.app_candidates("Chrome")[0].0, "Google Chrome");
        assert_eq!(
            e.app_candidates("browser")
                .iter()
                .map(|a| a.0.as_str())
                .collect::<Vec<_>>(),
            ["Firefox", "Google Chrome", "Microsoft Edge"]
        );
        assert_eq!(e.app_candidates("spotfy")[0].0, "Spotify");
        assert!(e
            .app_candidates("chat app")
            .iter()
            .all(|a| a.0 == "Discord"));
    }
    #[test]
    fn picks_change_order_only_when_learning_is_on() {
        let e = fixture();
        let edge = "shell:AppsFolder\\Microsoft Edge";
        e.remember_app_pick("browser", edge);
        e.set_options(super::super::EngineOptions {
            learn: true,
            ..Default::default()
        });
        assert_eq!(e.app_candidates("browser")[0].0, "Firefox");
        e.remember_app_pick("browser", edge);
        assert_eq!(e.app_candidates("browser")[0].0, "Microsoft Edge");
        assert_eq!(e.app_candidates("Firefox")[0].0, "Firefox");
        e.set_options(Default::default());
        assert_eq!(e.app_candidates("browser")[0].0, "Firefox");
    }

    #[test]
    #[ignore = "Local timing comparison with synthetic app and file names"]
    fn app_only_timing() {
        let mut entries: Vec<_> = (0..800)
            .map(|n| {
                Entry::new(
                    format!("Utility {n}"),
                    format!("shell:AppsFolder\\{n}"),
                    Kind::App,
                    None,
                )
            })
            .collect();
        entries.extend(
            (0..4000)
                .map(|n| Entry::new(format!("Other {n}"), format!("doc{n}"), Kind::File, None)),
        );
        let e = SearchEngine::new(
            LauncherIndex::for_test(entries),
            FileIndex::new(),
            pixo_core::no_wake(),
        );
        for fast in [false, true] {
            let now = std::time::Instant::now();
            for _ in 0..200 {
                if fast {
                    std::hint::black_box(e.app_candidates("Utility 212"));
                } else {
                    std::hint::black_box(e.compute("Utility 212", 0, true));
                }
            }
            eprintln!("app-only={fast} mean={:?}", now.elapsed() / 200);
        }
    }
}
