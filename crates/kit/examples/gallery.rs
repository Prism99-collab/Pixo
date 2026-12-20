//! Every control in every theme, as one picture: `cargo run -p pixo-kit --example gallery -- out.png [theme]`
use pixo_kit::*;
use pixo_ui::*;

fn panel(ui: &mut Ui, th: &Theme, o: Point) {
    ui.push_offset(o.x, o.y);
    let p = rect(0.0, 0.0, 440.0, 272.0);
    let r = if th.is_neon() { 0.0 } else { 30.0 };
    ui.cv.fill_rrect4(p, [0.0, 0.0, r, r], &th.body);
    ui.cv.text("21:47", rect(24.0, 0.0, 60.0, 34.0), &th.number(13.0).color(th.clock).middle());
    ui.cv.text("Sat 19 Dec", rect(68.0, 1.0, 120.0, 34.0), &th.text_dim(12.0).middle());
    ui.cv.text(th.name, rect(0.0, 0.0, 440.0, 34.0), &th.text_dim(12.0).semibold().center().middle());
    // a card with rows
    let c = rect(22.0, 40.0, 190.0, 112.0);
    card(ui, th, c, 14.0);
    heading(ui, th, rect(c.x + 12.0, c.y + 6.0, 150.0, 18.0), "Sound");
    for (i, (name, on)) in [("Typing sounds", true), ("Face sounds", false), ("Hints", true)].iter().enumerate() {
        let row = rect(c.x + 12.0, c.y + 26.0 + i as f32 * 27.0, c.w - 24.0, 26.0);
        switch_row(ui, th, mix(id("sw"), i as u64), row, name, "", *on);
    }
    // buttons
    let x = 224.0;
    capsule(ui, th, id("c1"), rect(x, 42.0, 62.0, 26.0), "Reset", Tone::Plain);
    capsule(ui, th, id("c2"), rect(x + 68.0, 42.0, 62.0, 26.0), "Start", Tone::Accent);
    capsule(ui, th, id("c3"), rect(x + 136.0, 42.0, 58.0, 26.0), "Delete", Tone::Danger);
    segment(ui, th, id("seg"), rect(x, 76.0, 194.0, 26.0), &["Focus", "Break", "Stopwatch"], 0);
    for (i, g) in ["\u{E892}", "\u{E768}", "\u{E893}", "\u{E8D6}", "\u{E713}"].iter().enumerate() {
        circle_button(ui, th, mix(id("cb"), i as u64), rect(x + i as f32 * 38.0, 110.0, 32.0, 32.0), g, 15.0);
    }
    let mut text = String::new();
    field(ui, th, id("f"), rect(22.0, 160.0, 190.0, 30.0), &mut text, "Search or ask Pixo");
    let pr = rect(x, 152.0, 194.0, 44.0);
    plate(ui, th, pr, th.button_radius);
    ui.cv.text("\u{E7F4}", rect(pr.x + 6.0, pr.y, 32.0, pr.h), &th.icon(16.0));
    ui.cv.text("Display", rect(pr.x + 40.0, pr.y + 7.0, 120.0, 16.0), &th.text(12.0).semibold());
    ui.cv.text("144 Hz · 100 %", rect(pr.x + 40.0, pr.y + 23.0, 140.0, 14.0), &th.text_dim(10.5));
    let mut bx = 22.0;
    for (t, c) in [("Charging", sys::GREEN), ("3 new", sys::BLUE), ("Hot", sys::RED), ("Low", sys::ORANGE), ("AI", sys::PURPLE)] {
        bx += badge(ui, th, pt(bx, 202.0), t, c) + 6.0;
    }
    let mut kx = 250.0;
    for k in ["Win", "Alt", "N"] {
        kx += keycap(ui, th, pt(kx, 203.0), k) + 3.0;
    }
    ui.cv.fill_rect(rect(22.0, 228.0, 396.0, 12.0), th.surface(0.1));
    ui.pop();
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "gallery.png".into());
    let only = std::env::args().nth(2);
    win::init_com();
    let g = Gfx::new(false).expect("graphics");
    let keys: Vec<&str> = match &only {
        Some(k) => vec![k.as_str()],
        None => pixo_kit::theme::ORDER.to_vec(),
    };
    let (cols, scale) = if keys.len() == 1 { (1, 2.0) } else { (3, 1.0) };
    let rows = keys.len().div_ceil(cols);
    let (w, h) = (cols as f32 * 460.0 + 20.0, rows as f32 * 292.0 + 20.0);
    let off = g.offscreen((w * scale) as u32, (h * scale) as u32, scale).expect("offscreen");
    let (mut input, mut st) = (Input::default(), UiState::default());
    input.mouse = pt(-100.0, -100.0);
    let mut cv = off.begin(&g);
    cv.fill_rect(rect(0.0, 0.0, w, h), rgb(0x3A4250));
    let mut ui = Ui::begin(cv, &mut input, &mut st, 0.0);
    for (i, k) in keys.iter().enumerate() {
        let th = Theme::for_key(k, 9);
        panel(&mut ui, &th, pt(20.0 + (i % cols) as f32 * 460.0, 20.0 + (i / cols) as f32 * 292.0));
    }
    let cv = ui.end();
    off.end(&g, cv).expect("end");
    off.save_png(&g, std::path::Path::new(&out)).expect("png");
    println!("saved {out}");
}
