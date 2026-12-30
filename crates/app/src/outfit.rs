//! The companion's right-click order and seasonal defaults.
use pixo_ui::{pt, rect, rgb, Color, Point, Ui};
const HATS: [&str; 7] = ["none", "beanie", "cap", "party", "crown", "santa", "witch"];
pub fn current(choice: &str, month: u32, day: u32) -> &str {
    if choice != "auto" {
        return choice;
    }
    match (month, day) {
        (12, 1..=26) => "santa",
        (12, 31) | (1, 1) => "party",
        (10, 24..=31) => "witch",
        _ => "none",
    }
}
pub fn next(hat: &str) -> &'static str {
    HATS.iter()
        .position(|h| *h == hat)
        .map_or("none", |i| HATS[(i + 1) % HATS.len()])
}
pub fn draw(ui: &mut Ui, c: Point, accent: Color, hat: &str, swing: f32, flex: f32) {
    let white = rgb(0xfafafa);
    match hat {
        "gaming" => {
            let band = accent.mix(white,0.36);
            let edge = pixo_ui::Stroke::round(1.55);
            ui.cv.arc(pt(c.x,c.y+0.2),9.2,267.,186.,band,&edge);
            for side in [-1.,1.] {
                let x=c.x+side*9.4;
                ui.cv.fill_rrect(rect(x-2.2,c.y-2.9,4.4,7.3),1.8,rgb(0x141424));
                ui.cv.fill_rrect(rect(x-1.5,c.y-2.2,3.,6.),1.3,band);
            }
            let mic=pt(c.x+4.7,c.y+5.6+flex*0.2);
            ui.cv.line(pt(c.x+9.,c.y+3.),mic,band,&pixo_ui::Stroke::round(1.));
            ui.cv.fill_ellipse(mic,1.5,1.,white);
        }
        "santa" => {
            ui.cv.fill_path(
                "M -8 -5 Q -4 -16 5 -11 L 10 -7 Q 6 -9 5 -7 L 7 -5 Z",
                c,
                1.,
                rgb(0xe6384e),
            );
            ui.cv
                .fill_rrect(rect(c.x - 8.5, c.y - 7.2, 16.8, 2.5), 1.25, white);
            ui.cv.fill_ellipse(
                pt(c.x + 9. + swing * 0.25, c.y - 7. + flex * 0.58),
                1.5,
                1.5,
                white,
            );
        }
        "beanie" => {
            ui.cv.fill_path(
                "M -7.5 -5.5 C -7.5 -12 7.5 -12 7.5 -5.5 Z",
                c,
                1.,
                rgb(0xb6354f),
            );
            ui.cv
                .fill_ellipse(pt(c.x + swing * 0.58, c.y - 10.5), 1.6, 1.6, white);
            ui.cv
                .fill_rrect(rect(c.x - 8., c.y - 6.4, 16., 2.5), 1., rgb(0xf26d72));
        }
        "cap" => {
            ui.cv
                .fill_path("M -7 -4 C -7 -13 6 -13 7 -4 Z", c, 1., accent);
            ui.cv.fill_rrect(
                rect(c.x + 1., c.y - 5. + flex * 0.29, 10., 1.7),
                0.8,
                accent.mix(rgb(0), 0.25),
            );
        }
        "crown" => ui.cv.fill_path(
            "M -6 -5 L -7 -11 L -3 -8 L 0 -12 L 3 -8 L 7 -11 L 6 -5 Z",
            c,
            1.,
            rgb(0xffd23f),
        ),
        "party" => {
            ui.cv
                .fill_path("M -5 -5 L -2 -12 L 5 -6 Z", c, 1., rgb(0xfd5685));
            ui.cv.fill_ellipse(
                pt(c.x - 2. + swing * 0.42, c.y - 11.5),
                1.3,
                1.3,
                rgb(0xffd23f),
            );
        }
        "witch" => {
            let purple = rgb(0x9856eb);
            ui.cv
                .fill_path("M -6 -5 L -2 -12 L 3 -12 L 1 -10 L 6 -5 Z", c, 1., purple);
            ui.cv.fill_ellipse(pt(c.x, c.y - 5.), 10., 1.4, purple);
        }
        _ => {}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seasonal_and_manual() {
        assert_eq!(current("auto", 12, 26), "santa");
        assert_eq!(current("auto", 12, 27), "none");
        assert_eq!(current("none", 12, 25), "none");
        assert_eq!(current("auto", 10, 24), "witch");
        assert_eq!(next("witch"), "none");
    }
}
