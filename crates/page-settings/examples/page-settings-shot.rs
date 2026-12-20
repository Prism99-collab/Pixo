//! Both pages in every theme and state, drawn off screen:
//! `cargo run -p pixo-page-settings --example page-settings-shot -- <outdir>` → `<outdir>/<state>-<theme>.png`
use pixo_core::settings::Settings;
use pixo_kit::{pages, Cmd, Cx, Menu, Page, Theme};
use pixo_page_settings::{loupe, ColorsPage, PagePicker, SettingsPage};
use pixo_ui::*;

const W: f32 = 440.0;
const H: f32 = 272.0;

enum What {
    Page(Box<dyn Page>),
    Picker(bool),
}

/// The open panel as the shell draws it: the status line, the page, the page bar.
fn panel(ui: &mut Ui, th: &Theme, title: &str) -> Rect {
    let p = rect(20.0, 20.0, W, H);
    let r = if th.is_neon() { 0.0 } else { 30.0 };
    ui.cv.fill_rrect4(p, [0.0, 0.0, r, r], &th.body);
    ui.cv.text("21:47", rect(p.x + 24.0, p.y, 60.0, 34.0), &th.number(13.0).color(th.clock).middle());
    ui.cv.text("Sun 20 Dec", rect(p.x + 68.0, p.y + 0.5, 120.0, 34.0), &th.text_dim(12.0).middle());
    ui.cv.text(title, rect(p.x, p.y, W, 34.0), &th.text_dim(12.0).semibold().center().middle());
    for i in 0..9 {
        let x = p.cx() - 9.0 * 14.0 + i as f32 * 28.0;
        if i == 7 {
            ui.cv.fill_rrect(rect(x - 1.5, p.bottom() - 21.0, 31.0, 17.0), th.radius(8.0), th.accent.a(0.2));
        }
        ui.cv.text(pages::GLYPHS[[0, 13, 7, 8, 1, 2, 3, 4, 5][i]], rect(x, p.bottom() - 22.0, 28.0, 19.0), &TextStyle::icon(11.0, th.ink.fade(if i == 7 { 1.0 } else { 0.55 })));
    }
    p
}

fn shoot(g: &Gfx, out: &std::path::Path, state: &str, key: &str, settings: &mut Settings, mut what: What, title: &str) {
    settings.theme = key.into();
    settings.neon = key == "neon";
    let th = Theme::from_settings(settings, 9);
    let off = g.offscreen(((W + 40.0) * 2.0) as u32, ((H + 40.0) * 2.0) as u32, 2.0).expect("offscreen");
    let (mut input, mut st) = (Input::default(), UiState::default());
    input.mouse = pt(-100.0, -100.0);
    let (mut cmds, mut menu) = (Vec::<Cmd>::new(), Menu::default());
    let mut picker = PagePicker::default();
    if let What::Picker(edit) = &what {
        picker.show(*edit);
    }
    for frame in 0..4 {
        let mut cv = off.begin(g);
        cv.fill_rect(rect(0.0, 0.0, W + 40.0, H + 40.0), rgb(0x3A4250));
        let mut ui = Ui::begin(cv, &mut input, &mut st, frame as f64 * 0.02);
        let p = panel(&mut ui, &th, title);
        let mut cx = Cx { th: &th, settings: &mut *settings, cmds: &mut cmds, menu: &mut menu, current: true };
        match &mut what {
            What::Page(page) => {
                if frame == 0 {
                    page.shown(&mut cx);
                }
                page.draw(&mut ui, &mut cx, rect(p.x, p.y + 34.0, W, page.height()));
            }
            What::Picker(_) => picker.draw(&mut ui, &mut cx, p, pages::COLORS),
        }
        let cv = ui.end();
        off.end(g, cv).expect("end");
        st.settle();
    }
    let file = out.join(format!("{state}-{key}.png"));
    off.save_png(g, &file).expect("png");
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "shots".into()));
    std::fs::create_dir_all(&out).expect("outdir");
    win::init_com();
    let g = Gfx::new(false).expect("graphics");
    let wake = pixo_core::no_wake;
    for key in pixo_kit::theme::ORDER {
        let fresh = || {
            let mut s = Settings::default();
            for c in [&mut s.color_accent, &mut s.color_glow, &mut s.color_edge, &mut s.color_clock, &mut s.color_panel, &mut s.color_pills] {
                *c = None;
            }
            s
        };
        for (state, tab, typed, answer) in [
            ("settings-display", 0, "", None),
            ("settings-behaviour", 1, "", None),
            ("settings-smart", 2, "", None),
            ("settings-found", 0, "sound", None),
            ("settings-nothing", 0, "teleport", None),
            ("settings-answer", 0, "how do I get the little character", Some("Turn on Companion below: a little character drops by on a swing, and leaves again when you get busy. [[setting:Companion]]")),
        ] {
            shoot(&g, &out, state, key, &mut fresh(), What::Page(Box::new(SettingsPage::new(wake()).sample(tab, typed, answer))), "Settings");
        }
        shoot(&g, &out, "colors-auto", key, &mut fresh(), What::Page(Box::new(ColorsPage::new(wake()))), "Colors");
        let mut mine = fresh();
        mine.color_accent = Some("#3FA9F5".into());
        mine.color_glow = Some("#0B5ED7".into());
        mine.color_edge = Some("#64D2FF".into());
        mine.color_pills = Some("#64D2FF".into());
        mine.color_clock = Some("#BFE9FF".into());
        shoot(&g, &out, "colors-ocean", key, &mut mine.clone(), What::Page(Box::new(ColorsPage::new(wake()).with_paint(1))), "Colors");
        mine.color_panel = Some("#3A1030".into());
        shoot(&g, &out, "colors-panel", key, &mut mine, What::Page(Box::new(ColorsPage::new(wake()).with_paint(4))), "Colors");
        shoot(&g, &out, "picker-all", key, &mut fresh(), What::Picker(false), "Colors");
        let mut pinned = fresh();
        pinned.pinned_pages = Some(vec![13, 7, 8, 2, 4, 5]);
        shoot(&g, &out, "picker-edit", key, &mut pinned, What::Picker(true), "Colors");
    }

    // the pick-a-colour loupe, on a made-up screen (the real one is never read here)
    let screen = loupe::Screen::sample(400, 300, |x, y| {
        let c = Color::from_hsv(x as f32 * 0.9, 0.35 + (y % 97) as f32 / 150.0, if (x / 6 + y / 6) % 2 == 0 { 1.0 } else { 0.82 });
        ((c.r * 255.0) as u32) << 16 | ((c.g * 255.0) as u32) << 8 | (c.b * 255.0) as u32
    });
    let off = g.offscreen(800, 600, 2.0).expect("offscreen");
    let (mut input, mut st) = (Input::default(), UiState::default());
    let mut cv = off.begin(&g);
    for y in (0..300).step_by(2) {
        for x in (0..400).step_by(2) {
            cv.fill_rect(rect(x as f32, y as f32, 2.0, 2.0), screen.color(x, y));
        }
    }
    let mut ui = Ui::begin(cv, &mut input, &mut st, 0.0);
    let bounds = rect(0.0, 0.0, 400.0, 300.0);
    loupe::draw(&mut ui, &screen, 96, 40, pt(96.0, 40.0), bounds);
    loupe::draw_hint(&mut ui, bounds);
    let cv = ui.end();
    off.end(&g, cv).expect("end");
    off.save_png(&g, &out.join("loupe.png")).expect("png");
    println!("saved to {}", out.display());
}
