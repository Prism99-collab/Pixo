//! The Music page in every theme and state, off screen:
//! `cargo run -p pixo-page-music --example page-music-shot -- <outdir> [theme] [state]` → `<outdir>/<state>-<theme>.png`
use pixo_kit::{Cx, Menu, Page, Theme};
use pixo_page_music::{MusicPage, Sample};
use pixo_ui::*;

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "shots".into()));
    let (only_theme, only_state) = (std::env::args().nth(2), std::env::args().nth(3));
    let _ = std::fs::create_dir_all(&out);
    win::init_com();
    let g = Gfx::new(false).expect("graphics");
    let states: [(&str, Sample, &str); 11] = [
        ("lyrics", Sample::Playing, "lyrics"),
        ("stage", Sample::Playing, "stage"),
        ("cover", Sample::Playing, "cover"),
        ("disc", Sample::Playing, "disc"),
        ("untimed", Sample::Untimed, "lyrics"),
        ("empty", Sample::Empty, "lyrics"),
        ("sheet", Sample::Sheet, "lyrics"),
        ("mixer", Sample::Mixer, "lyrics"),
        ("listening", Sample::Listening, "lyrics"),
        ("found", Sample::Found, "lyrics"),
        ("notfound", Sample::NotFound, "lyrics"),
    ];
    let (w, h, scale) = (480.0, 312.0, 2.0);
    for key in pixo_kit::theme::ORDER {
        if only_theme.as_deref().is_some_and(|t| t != "all" && t != key) {
            continue;
        }
        let th = Theme::for_key(key, 9);
        for (name, sample, view) in states {
            if only_state.as_deref().is_some_and(|s| s != name) {
                continue;
            }
            let mut page = MusicPage::sample_of(sample);
            let mut settings = pixo_core::settings::Settings::default();
            settings.music_view = view.to_string();
            let (mut cmds, mut menu) = (Vec::new(), Menu::default());
            let off = g.offscreen((w * scale) as u32, (h * scale) as u32, scale).expect("offscreen");
            let (mut input, mut st) = (Input::default(), UiState::default());
            input.mouse = pt(-100.0, -100.0);
            page.shown(&mut Cx { th: &th, settings: &mut settings, cmds: &mut cmds, menu: &mut menu, current: true });
            for frame in 0..8 {
                if frame == 7 {
                    st.settle();
                }
                let mut cv = off.begin(&g);
                cv.fill_rect(rect(0.0, 0.0, w, h), rgb(0x3A4250));
                let mut ui = Ui::begin(cv, &mut input, &mut st, 3.0 + frame as f64 * 0.12);
                ui.push_offset(20.0, 20.0);
                let panel = rect(0.0, 0.0, 440.0, 272.0);
                let r = if th.is_neon() { 0.0 } else { 30.0 };
                ui.cv.fill_rrect4(panel, [0.0, 0.0, r, r], &th.body);
                ui.cv.text("21:47", rect(24.0, 0.0, 60.0, 34.0), &th.number(13.0).color(th.clock).middle());
                ui.cv.text("Music", rect(0.0, 0.0, 440.0, 34.0), &th.text_dim(12.0).semibold().center().middle());
                for i in 0..7 {
                    ui.cv.fill_circle(pt(220.0 + (i as f32 - 3.0) * 14.0, 261.0), if i == 1 { 3.0 } else { 2.0 }, th.ink.fade(if i == 1 { 0.9 } else { 0.25 }));
                }
                let mut cx = Cx { th: &th, settings: &mut settings, cmds: &mut cmds, menu: &mut menu, current: true };
                page.draw(&mut ui, &mut cx, rect(0.0, 34.0, 440.0, 216.0));
                ui.pop();
                let cv = ui.end();
                off.end(&g, cv).expect("end");
            }
            let file = out.join(format!("{name}-{key}.png"));
            off.save_png(&g, &file).expect("png");
        }
    }
    println!("saved to {}", out.display());
}
