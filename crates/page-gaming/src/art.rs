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

type Artwork = (Arc<Icon>, Option<Color>);

#[derive(Default)]
pub(super) struct Cache {
    banner_game: Option<(pixo_ui::Id, bool)>,
    images: HashMap<String, Option<(Image, Option<Color>)>>,
    // Evict one old bitmap at a time instead of flashing the entire grid.
    order: std::collections::VecDeque<String>,
    pending: HashSet<String>,
    tx: Option<mpsc::SyncSender<(String, bool)>>,
    rx: Option<mpsc::Receiver<(String, Option<Artwork>)>>,
}

impl Cache {
    pub fn retry_missing(&mut self) {
        self.images.retain(|_, image| image.is_some());
        self.order.retain(|key| self.images.contains_key(key));
    }
    pub fn pump(&mut self, ui: &mut Ui) {
        if let Some(rx) = &self.rx {
            // Don't upload a whole newly scanned library in one frame.
            for _ in 0..3 {
                let (key, data) = match rx.try_recv() {
                    Ok(item) => item,
                    Err(mpsc::TryRecvError::Empty) => return,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.pending.clear();
                        self.tx = None;
                        self.rx = None;
                        return;
                    }
                };
                self.pending.remove(&key);
                if self.images.len() >= 64 {
                    if let Some(old) = self.order.pop_front() {
                        self.images.remove(&old);
                    }
                }
                self.order.push_back(key.clone());
                self.images.insert(
                    key,
                    data.and_then(|(pic, tint)| {
                        ui.cv
                            .g
                            .image_from_bgra(pic.width, pic.height, &pic.bgra)
                            .map(|img| (img, tint))
                    }),
                );
            }
            if !self.pending.is_empty() { ui.animate(); }
        }
    }
    fn request(&mut self, key: &str, cover: bool, wake: Option<&Wake>) {
        if key.is_empty() || self.images.contains_key(key) || self.pending.contains(key) {
            return;
        }
        let Some(wake) = wake else { return };
        if self.tx.is_none() {
            let (tx, inbox) = mpsc::sync_channel::<(String, bool)>(16);
            let (send, rx) = mpsc::sync_channel(4);
            let wake = wake.clone();
            if std::thread::Builder::new()
                .name("gaming-art".into())
                .spawn(move || {
                    pixo_ui::win::init_com();
                    for (path, wide) in inbox {
                        let data = load_art(&path, wide).map(|pic| {
                            let tint = icons::accent(&pic)
                                .map(|(r, g, b)| rgb(u32::from_be_bytes([0, r, g, b])));
                            (pic, tint)
                        });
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
    fn icon_source<'a>(&self, g: &'a Game) -> &'a str {
        if (g.icon.is_empty() || matches!(self.images.get(&g.icon), Some(None)))
            && std::path::Path::new(&g.executable)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            &g.executable
        } else {
            &g.icon
        }
    }
    pub fn tint(&self, g: &Game, th: &Theme) -> Color {
        let palette = [0x50DDDE, 0xA88DFF, 0xF69769, 0x6AABFF, 0xE087CB, 0x93DF99];
        let default = rgb(palette[id(&g.name) as usize % palette.len()]);
        let tint = self
            .images
            .get(self.icon_source(g))
            .and_then(|s| s.as_ref()?.1)
            .or_else(|| self.images.get(&g.cover).and_then(|s| s.as_ref()?.1))
            .unwrap_or(default);
        th.c(tint.mix(th.ink, 0.18))
    }
    pub fn icon(&mut self, ui: &mut Ui, g: &Game, r: Rect, color: Color, wake: Option<&Wake>) {
        let source = self.icon_source(g);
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
    pub fn banner(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        g: &Game,
        r: Rect,
        wake: Option<&Wake>,
        library_hover: Option<f32>,
    ) {
        let c = self.tint(g, th);
        let hover = library_hover.unwrap_or_default();
        self.request(&g.cover, true, wake);
        // One short reveal whenever the highlighted game changes. No ambient
        // repaint timer, and hover never moves the actual launch target.
        let current = id(&g.id);
        let progress = if ui.st.reduce_motion || th.quiet {
            1.
        } else {
            let key = id("game.banner.appear");
            let key_frame = (current, library_hover.is_some());
            if self.banner_game != Some(key_frame) {
                self.banner_game = Some(key_frame);
                ui.tween_restart(key, 0.);
            }
            ui.tween(key, 1., 0.38, pixo_ui::Ease::OutCubic)
        };
        let drift = if ui.st.reduce_motion || th.quiet {
            0.
        } else {
            6. * hover - 17. * (1. - progress)
        };
        ui.push_clip_rrect(r, 11.);
        ui.cv.fill_rrect(
            r,
            0.,
            Paint::horizontal(&[stop(0., c.a(0.24)), stop(1., c.a(0.06))]),
        );
        if let Some(Some((img, _))) = self.images.get(&g.cover) {
            let zoom = if th.quiet || ui.st.reduce_motion {
                0.
            } else {
                5. * (1. - progress) + 2. * hover
            };
            ui.cv.image(img, r.inset(-zoom), 0., 0.54, Fit::Cover);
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
            // Offset racing stripes echo the game's icon colour. Leave the
            // label area clean and vary the slant slightly between games.
            let lean = 21. + (current % 24) as f32;
            for (i, (width, alpha)) in [(2., 0.19), (6., 0.16), (15., 0.13), (29., 0.08)]
                .into_iter()
                .enumerate()
            {
                let x = r.right() - [123., 111., 93., 62.][i] + drift * (1. - i as f32 * 0.16);
                ui.cv.line(
                    pt(x - lean * 0.5, r.bottom() + 4.),
                    pt(x + lean * 0.5, r.y - 4.),
                    c.a(alpha + hover * 0.06),
                    &Stroke::round(width),
                );
            }
        }
        ui.cv.fill_ellipse(
            pt(r.x + 34., r.cy()),
            65.,
            r.h,
            Paint::radial(&[stop(0., c.a(0.28 + hover * 0.12)), stop(1., c.a(0.))]),
        );
        ui.cv.fill_rrect(
            rect(r.x + 11., r.bottom() - 2., (r.w * 0.28) * progress, 2.),
            1.,
            Paint::horizontal(&[stop(0., c.a(0.)), stop(0.24, c.a(0.85)), stop(1., c.a(0.))]),
        );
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
