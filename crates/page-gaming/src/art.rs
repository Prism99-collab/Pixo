use super::*;
use pixo_search::icons::{self, Icon};
use pixo_ui::{Fit, Image};

// Never ask the shell for an icon file's association before trying its pixels.
// A working launcher can have a missing custom icon, so keep its exe as backup.
fn load_art(path: &str, wide: bool) -> Option<Arc<Icon>> {
    let ico = std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"));
    if wide || ico || icons::is_image(path) {
        let picture = icons::thumbnail(path, if wide { 400 } else { 96 })
            .filter(|p| p.bgra.chunks_exact(4).any(|pixel| pixel[3] > 8));
        if picture.is_some() || !ico {
            return picture.map(Arc::new);
        }
    }
    icons::for_path(path)
}

fn initials(name: &str) -> String {
    let mut words = name
        .split_whitespace()
        .filter_map(|s| s.chars().find(|c| c.is_alphanumeric()));
    let Some(first) = words.next() else {
        return "?".into();
    };
    let mut out = String::with_capacity(8);
    out.push(first.to_ascii_uppercase());
    if let Some(last) = words.last() {
        out.push(last.to_ascii_uppercase());
    }
    out
}

#[derive(Default)]
pub(super) struct Cache {
    images: HashMap<String, Option<(Image, Option<Color>)>>,
    // Evict one old bitmap at a time instead of flashing the entire grid.
    order: std::collections::VecDeque<String>,
    pending: HashSet<String>,
    tx: Option<mpsc::SyncSender<(String, bool)>>,
    rx: Option<mpsc::Receiver<(String, Option<Arc<Icon>>)>>,
}

impl Cache {
    pub fn retry_missing(&mut self) {
        self.images.retain(|_, image| image.is_some());
        self.order.retain(|key| self.images.contains_key(key));
    }
    pub fn pump(&mut self, ui: &mut Ui) {
        if let Some(rx) = &self.rx {
            while let Ok((key, data)) = rx.try_recv() {
                self.pending.remove(&key);
                if self.images.len() >= 64 {
                    if let Some(old) = self.order.pop_front() {
                        self.images.remove(&old);
                    }
                }
                self.order.push_back(key.clone());
                self.images.insert(
                    key,
                    data.and_then(|pic| {
                        let tint = icons::accent(&pic)
                            .map(|(r, g, b)| rgb(u32::from_be_bytes([0, r, g, b])));
                        ui.cv
                            .g
                            .image_from_bgra(pic.width, pic.height, &pic.bgra)
                            .map(|img| (img, tint))
                    }),
                );
            }
        }
    }
    fn request(&mut self, key: &str, cover: bool, wake: Option<&Wake>) {
        if key.is_empty() || self.images.contains_key(key) || self.pending.contains(key) {
            return;
        }
        let Some(wake) = wake else { return };
        if self.tx.is_none() {
            let (tx, inbox) = mpsc::sync_channel::<(String, bool)>(16);
            let (send, rx) = mpsc::channel();
            let wake = wake.clone();
            if std::thread::Builder::new()
                .name("gaming-art".into())
                .spawn(move || {
                    pixo_ui::win::init_com();
                    for (path, wide) in inbox {
                        let data = load_art(&path, wide);
                        if send.send((path, data)).is_err() {
                            break;
                        }
                        wake();
                    }
                })
                .is_err()
            {
                return;
            }
            self.tx = Some(tx);
            self.rx = Some(rx);
        }
        if self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.try_send((key.to_owned(), cover)).is_ok())
        {
            self.pending.insert(key.to_owned());
        }
    }
    pub fn tint(&self, g: &Game, th: &Theme) -> Color {
        let palette = [0x50DDDE, 0xA88DFF, 0xF69769, 0x6AABFF, 0xE087CB, 0x93DF99];
        let default = rgb(palette[id(&g.name) as usize % palette.len()]);
        let tint = self
            .images
            .get(&g.icon)
            .and_then(|s| s.as_ref()?.1)
            .unwrap_or(default);
        th.c(tint.mix(th.ink, 0.18))
    }
    pub fn icon(&mut self, ui: &mut Ui, g: &Game, r: Rect, color: Color, wake: Option<&Wake>) {
        let mut source = &g.icon;
        if (source.is_empty() || matches!(self.images.get(source), Some(None)))
            && std::path::Path::new(&g.executable)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            source = &g.executable;
        }
        self.request(source, false, wake);
        if let Some(Some((image, _))) = self.images.get(source) {
            ui.cv.image(image, r, 5., 1., Fit::Contain);
        } else {
            ui.cv.fill_rrect(
                r,
                r.w * 0.26,
                Paint::vertical(&[stop(0., color.a(0.4)), stop(1., color.a(0.09))]),
            );
            ui.cv.text(
                &initials(&g.name),
                r,
                &pixo_ui::TextStyle::new(r.w * 0.39, color)
                    .bold()
                    .center()
                    .middle()
                    .trim(),
            );
        }
    }
    pub fn banner(&mut self, ui: &mut Ui, th: &Theme, g: &Game, r: Rect, wake: Option<&Wake>) {
        let c = self.tint(g, th);
        self.request(&g.cover, true, wake);
        ui.push_clip_rrect(r, 11.);
        ui.cv.fill_rrect(
            r,
            0.,
            Paint::horizontal(&[stop(0., c.a(0.24)), stop(1., c.a(0.06))]),
        );
        if let Some(Some((img, _))) = self.images.get(&g.cover) {
            ui.cv.image(img, r, 0., 0.54, Fit::Cover);
            ui.cv.fill_rrect(
                r,
                0.,
                Paint::horizontal(&[
                    stop(0., th.top.a(0.94)),
                    stop(0.5, th.top.a(0.76)),
                    stop(1., th.top.a(0.23)),
                ]),
            );
        } else {
            let center = pt(r.right() - 72., r.bottom() + 7.);
            for i in 0..14 {
                ui.cv.arc(
                    center,
                    26. + i as f32 * 6.,
                    270.,
                    180.,
                    c.a(0.25 - i as f32 * 0.014),
                    &Stroke::round(1.2),
                );
            }
        }
        ui.pop();
        ui.cv.stroke_rrect(r.inset(0.5), 10.5, c.a(0.22), 1.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_art_has_a_readable_label() {
        assert_eq!(initials("Teamfight Tactics"), "TT");
        assert_eq!(initials("VALORANT"), "V");
        assert_eq!(initials("東京 2025"), "東2");
        assert_eq!(initials("   "), "?");
    }

    #[test]
    #[ignore = "Opt-in check against a local library without launching games"]
    fn local_library_art() {
        let file = std::env::var_os("PIXO_TEST_LIBRARY").unwrap();
        let data: Library = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        pixo_ui::win::init_com();
        let mut icons = 0;
        let mut distinct = HashSet::new();
        let mut ico = 0;
        for game in data
            .games
            .iter()
            .filter(|g| g.installed && !g.icon.is_empty())
        {
            let pic = load_art(&game.icon, false).expect("missing icon pixels");
            assert!(pic.bgra.chunks_exact(4).any(|p| p[3] > 8));
            if game.icon.to_ascii_lowercase().ends_with(".ico") {
                ico += 1;
                distinct.insert(pic.bgra.clone());
            }
            icons += 1;
        }
        assert!(icons > 0);
        if let Some(preview) = std::env::var_os("PIXO_TEST_GAME_GRID") {
            // Only the library grid, no user paths, account details or play history.
            let gfx = pixo_ui::Gfx::new(true).unwrap();
            let surface = gfx.offscreen(880, 432, 2.).unwrap();
            let th = Theme::for_key("prism", 12);
            let mut page = GamingPage {
                db: Arc::new(data),
                sort: 2,
                loaded: true,
                demo: true,
                revision: Some(history::revision()),
                refilter: true,
                wake: Some(Arc::new(|| {})),
                ..Default::default()
            };
            let mut state = pixo_ui::UiState::default();
            let mut input = pixo_ui::Input::default();
            let mut settings = pixo_core::settings::Settings::default();
            let mut menu = pixo_kit::Menu::default();
            let mut cmds = Vec::new();
            for frame in 0..100 {
                let mut ui = Ui::begin(
                    surface.begin(&gfx),
                    &mut input,
                    &mut state,
                    frame as f64 / 60.,
                );
                let mut cx = Cx {
                    th: &th,
                    cmds: &mut cmds,
                    settings: &mut settings,
                    menu: &mut menu,
                    current: true,
                };
                let r = rect(0., 0., 440., 216.);
                ui.cv.fill_rrect(r, 0., th.top);
                page.draw(&mut ui, &mut cx, r);
                surface.end(&gfx, ui.end()).unwrap();
                input.end_frame();
                if page.art.pending.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            assert!(!page.art.images.is_empty() && page.art.pending.is_empty());
            surface
                .save_png(&gfx, std::path::Path::new(&preview))
                .unwrap();
        }
        println!(
            "{icons} visible game icons, {ico} ICO files, {} distinct ICO images",
            distinct.len()
        );
    }
}
