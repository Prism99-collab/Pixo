//! Debounce message search like LauncherChat. Each request has its own receiver,
//! so an older disk read cannot change the active selection.
use super::*;

type Hits = Vec<(chat_store::Info, String)>;

#[derive(Default)]
pub(super) struct History {
    query: Option<String>,
    due: f64,
    loading: Option<Receiver<Hits>>,
    hits: Option<Hits>,
}

impl History {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    fn schedule(&mut self, query: &str, now: f64) {
        if self.query.as_deref() == Some(query) {
            return;
        }
        self.query = Some(query.into());
        self.due = now + if query.is_empty() { 0. } else { 0.115 };
        self.loading = None;
        self.hits = None;
    }

    fn receive(&mut self) {
        let Some(rx) = &self.loading else { return };
        match rx.try_recv() {
            Ok(hits) => self.hits = Some(hits),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => self.hits = Some(Vec::new()),
        }
        self.loading = None;
    }

    pub(super) fn results(
        &mut self,
        ui: &mut Ui,
        query: &str,
        wake: Option<&Wake>,
        recent: &[chat_store::Info],
    ) -> Option<&[(chat_store::Info, String)]> {
        let query = query.trim();
        self.schedule(query, ui.st.time);
        self.receive();
        if self.hits.is_none() && self.loading.is_none() {
            let Some(wake) = wake.cloned() else {
                // Offline previews have an in-memory sample instead of a profile.
                self.hits = Some(recent.iter().cloned().map(|c| (c, String::new())).collect());
                return self.hits.as_deref();
            };
            let delay = self.due - ui.st.time;
            if delay > 0. {
                ui.wake_in(delay);
                return None;
            }
            let (tx, rx) = mpsc::channel();
            self.loading = Some(rx);
            let filter = query.to_owned();
            std::thread::spawn(move || {
                let hits = if filter.chars().count() < 2 {
                    chat_store::list()
                        .into_iter()
                        .map(|c| (c, String::new()))
                        .collect()
                } else {
                    chat_store::search(&filter)
                };
                if tx.send(hits).is_ok() {
                    wake();
                }
            });
        }
        self.hits.as_deref()
    }
}

#[test]
fn newer_search_drops_old_results_and_clears_excerpts() {
    let mut history = History::default();
    history.schedule("old", 1.);
    let (tx, rx) = mpsc::channel();
    history.loading = Some(rx);
    history.schedule("fresh", 1.02);
    assert!(tx.send(vec![(Default::default(), "stale".into())]).is_err());
    assert!(history.due > 1.13);
    let (tx, rx) = mpsc::channel();
    history.loading = Some(rx);
    tx.send(vec![(Default::default(), "matched".into())])
        .unwrap();
    history.receive();
    assert_eq!(history.hits.as_ref().unwrap()[0].1, "matched");
    history.schedule("", 2.);
    assert!(history.hits.is_none());
    assert_eq!(history.due, 2.);
}
