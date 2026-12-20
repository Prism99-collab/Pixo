//! Draws a little of everything to a PNG: `cargo run -p pixo-ui --example smoke -- out.png`
use pixo_ui::*;

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "smoke.png".into());
    win::init_com();
    let g = Gfx::new(false).expect("graphics");
    let off = g.offscreen(880, 600, 2.0).expect("offscreen");
    let mut cv = off.begin(&g);
    let (ink, dim) = (Color::WHITE, argb(0xC4FFFFFF));
    cv.fill_rect(rect(0.0, 0.0, 440.0, 300.0), rgb(0x2B3440));
    let body = Paint::vertical(&[stop(0.0, Color::BLACK), stop(0.55, Color::BLACK), stop(1.0, rgb(0x0B0B0E))]);
    cv.fill_rrect4(rect(20.0, 0.0, 400.0, 220.0), [0.0, 0.0, 30.0, 30.0], &body);
    cv.text("21:47", rect(44.0, 8.0, 100.0, 20.0), &TextStyle::new(13.0, ink).semibold().tabular());
    cv.text("Saturday 19 December", rect(88.0, 9.0, 200.0, 20.0), &TextStyle::new(12.0, dim));
    cv.fill_rrect(rect(42.0, 40.0, 64.0, 64.0), 14.0, rgb(0x1E1E21));
    cv.text("\u{E8D6}", rect(42.0, 40.0, 64.0, 64.0), &TextStyle::icon(22.0, argb(0x55FFFFFF)));
    cv.text("Nothing playing", rect(118.0, 50.0, 260.0, 22.0), &TextStyle::new(16.0, ink).semibold());
    cv.text("Play something and it shows up here. مرحبا 👋", rect(118.0, 72.0, 280.0, 18.0), &TextStyle::new(12.0, dim).trim());
    // a switch, a capsule with a glow, a path, an arc
    cv.fill_rrect(rect(42.0, 124.0, 36.0, 21.0), 10.5, rgb(0x30D158));
    cv.fill_circle(pt(67.5, 134.5), 8.5, Color::WHITE);
    cv.glow_rrect(rect(100.0, 122.0, 90.0, 26.0), 13.0, rgb(0x5E5CE6).a(0.6), 8.0);
    cv.fill_rrect(rect(100.0, 122.0, 90.0, 26.0), 13.0, Paint::diagonal(&[stop(0.0, rgb(0x5E5CE6)), stop(1.0, rgb(0x3A38B0))]));
    cv.stroke_rrect(rect(100.0, 122.0, 90.0, 26.0), 13.0, argb(0x30FFFFFF), 1.0);
    cv.text("Start", rect(100.0, 122.0, 90.0, 26.0), &TextStyle::new(11.5, ink).center().middle());
    let wifi = "M2,8 Q11,0.4 20,8 M5,11.2 Q11,6.1 17,11.2 M8,14.4 Q11,11.8 14,14.4 M10.55,17.5 L11.45,17.5";
    cv.stroke_path(wifi, pt(210.0, 124.0), 1.0, rgb(0xEBECF1), &Stroke::round(1.7));
    cv.arc(pt(270.0, 135.0), 11.0, -90.0, 250.0, rgb(0x0A84FF), &Stroke::round(3.0));
    off.end(&g, cv).expect("end");
    off.save_png(&g, std::path::Path::new(&out)).expect("png");
    println!("saved {out}");
}
