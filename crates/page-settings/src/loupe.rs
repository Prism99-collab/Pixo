//! Pick colour: the screen holds still, a loupe follows the pointer with the pixels under it eleven times over and
//! their colour as HEX; a click copies it. The screen is read once, as it was when the picker opened (so the loupe
//! never sees itself); nothing is kept after.
//!
//! Here: the picture of the screen, the loupe's drawing and the picked colour's words. The window over every
//! screen (cross cursor, arrows move a pixel, Shift ten, Enter / Space / click picks, Esc / right-click leaves,
//! losing focus leaves) is the shell's: it calls `Screen::capture` once the notch has closed (260 ms), draws
//! `draw` and `draw_hint` each time the pointer moves, and shows `picked` as a notice.

use pixo_core::loc::t;
use pixo_kit::Cmd;
use pixo_ui::{argb, black, pt, rect, white, Color, Font, Point, Rect, Stroke, TextStyle, Ui};
use windows::Win32::Graphics::Gdi::{BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};

pub const CELLS: i32 = 11;
pub const ZOOM: f32 = 11.0;
/// The loupe's side: 121 px, the pixel you're on in the middle.
pub const LOUPE: f32 = CELLS as f32 * ZOOM;
/// The card round it: the loupe, then the swatch and the code.
pub const CARD_W: f32 = LOUPE + 12.0;
pub const CARD_H: f32 = LOUPE + 45.0;

/// Every screen's pixels at one moment, in real pixels from the virtual desktop's corner.
pub struct Screen {
    pub x0: i32,
    pub y0: i32,
    pub w: i32,
    pub h: i32,
    /// 0x00RRGGBB, top row first.
    pub px: Vec<u32>,
}

impl Screen {
    /// Reads every screen once. None when Windows won't let the screen be read.
    pub fn capture() -> Option<Screen> {
        unsafe {
            let (x0, y0) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            Self::capture_rect(x0, y0, w, h)
        }
    }

    /// Limit an explicit chat capture to the primary monitor.
    pub fn primary() -> Option<Screen> {
        use windows::Win32::UI::WindowsAndMessaging::{SM_CXSCREEN, SM_CYSCREEN};
        unsafe { Self::capture_rect(0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    fn capture_rect(x0:i32, y0:i32, w:i32, h:i32) -> Option<Screen> {
        unsafe {
            if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 64_000_000 {
                return None;
            }
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bmp.into());
            let copied = BitBlt(mem, 0, 0, w, h, Some(screen), x0, y0, SRCCOPY).is_ok();
            SelectObject(mem, old);
            let mut px = vec![0u32; (w as usize) * (h as usize)];
            let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let rows = if copied { GetDIBits(mem, bmp, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) } else { 0 };
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            if rows != h {
                pixo_core::log!("pick colour: screen not readable");
                return None;
            }
            Some(Screen { x0, y0, w, h, px })
        }
    }

    /// A picture to try the loupe on without reading the screen.
    pub fn sample(w: i32, h: i32, at: impl Fn(i32, i32) -> u32) -> Screen {
        let mut px = Vec::with_capacity((w.max(0) * h.max(0)) as usize);
        for y in 0..h {
            for x in 0..w {
                px.push(at(x, y) & 0xFFFFFF);
            }
        }
        Screen { x0: 0, y0: 0, w, h, px }
    }

    /// The pixel at a place on the screen (the nearest one, past an edge).
    pub fn rgb(&self, sx: i32, sy: i32) -> u32 {
        if self.w <= 0 || self.h <= 0 {
            return 0;
        }
        let (x, y) = ((sx - self.x0).clamp(0, self.w - 1), (sy - self.y0).clamp(0, self.h - 1));
        self.px.get((y * self.w + x) as usize).copied().unwrap_or(0) & 0xFFFFFF
    }

    pub fn color(&self, sx: i32, sy: i32) -> Color {
        pixo_ui::rgb(self.rgb(sx, sy))
    }
}

pub fn hex(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0xFFFFFF)
}

pub fn rgb_text(rgb: u32) -> String {
    format!("rgb({}, {}, {})", (rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF)
}

/// Where the card goes: beside the pointer, below and to the right; on the other side near an edge of the
/// screen the pointer is on (`bounds`, in the window's units).
pub fn card_at(pointer: Point, bounds: Rect) -> Point {
    let (mut x, mut y) = (pointer.x + 20.0, pointer.y + 20.0);
    if x + CARD_W > bounds.right() - 8.0 {
        x = pointer.x - 20.0 - CARD_W;
    }
    if y + CARD_H > bounds.bottom() - 8.0 {
        y = pointer.y - 20.0 - CARD_H;
    }
    pt(x.max(bounds.x + 8.0).round(), y.max(bounds.y + 8.0).round())
}

/// Draws the loupe's card for the pixel at (`sx`, `sy`) of the screen; `pointer` and `bounds` in the window's units.
pub fn draw(ui: &mut Ui, screen: &Screen, sx: i32, sy: i32, pointer: Point, bounds: Rect) {
    let o = card_at(pointer, bounds);
    let card = rect(o.x, o.y, CARD_W, CARD_H);
    // (its own dark card whatever the theme: it sits on the desktop, not in the notch)
    ui.cv.glow_rrect(card.offset(0.0, 3.0), 14.0, black(0.45), 8.0);
    ui.cv.fill_rrect(card, 14.0, argb(0xF4121213));
    ui.cv.stroke_rrect(card, 14.0, argb(0x1EECEBE8), 1.0);
    let lens = rect(card.x + 6.0, card.y + 6.0, LOUPE, LOUPE);
    ui.cv.push_clip_rrect(lens, 9.0);
    // cell by cell: enlarged as a picture, the pixels would be smoothed into each other
    for j in 0..CELLS {
        for i in 0..CELLS {
            let c = screen.color(sx + i - CELLS / 2, sy + j - CELLS / 2);
            ui.cv.fill_rect(rect(lens.x + i as f32 * ZOOM, lens.y + j as f32 * ZOOM, ZOOM + 0.1, ZOOM + 0.1), c);
        }
    }
    // one overlay separates the magnified pixels without tinting the sample at their centres
    for i in 1..CELLS {
        let at = i as f32 * ZOOM;
        ui.cv.line(pt(lens.x + at, lens.y), pt(lens.x + at, lens.bottom()), black(0.2), &Stroke::new(0.75));
        ui.cv.line(pt(lens.x, lens.y + at), pt(lens.right(), lens.y + at), black(0.2), &Stroke::new(0.75));
    }
    ui.cv.pop();
    // the pixel you're on: a hairline square, dark outside and light inside, readable on any colour
    let mid = (CELLS / 2) as f32 * ZOOM;
    let here = rect(lens.x + mid, lens.y + mid, ZOOM, ZOOM);
    ui.cv.stroke_rrect(here.inset(-1.0), 0.0, black(0.69), 1.0);
    ui.cv.stroke_rrect(here, 0.0, Color::WHITE, 1.0);

    let now = screen.rgb(sx, sy);
    let code = hex(now);
    let st = TextStyle::new(14.0, Color::WHITE).font(Font::MONO).semibold().middle();
    let w = ui.cv.measure(&code, &st, f32::INFINITY).w;
    let row = rect(card.cx() - (28.0 + w) / 2.0, lens.bottom() + 9.0, 28.0 + w, 20.0);
    ui.cv.fill_rrect(rect(row.x, row.y, 20.0, 20.0), 5.0, pixo_ui::rgb(now));
    ui.cv.stroke_rrect(rect(row.x, row.y, 20.0, 20.0), 5.0, white(0.19), 1.0);
    ui.cv.text(&code, rect(row.x + 28.0, row.y, w + 2.0, 20.0), &st);
}

/// The line at the bottom of the screen saying what the keys do (`bounds`: the screen, in the window's units).
pub fn draw_hint(ui: &mut Ui, bounds: Rect) {
    let text = t("Click to copy · arrows move a pixel · Esc to leave");
    let st = TextStyle::new(12.0, white(0.91)).center().middle();
    let w = ui.cv.measure(&text, &st, f32::INFINITY).w.ceil() + 28.0;
    let r = rect(bounds.cx() - w / 2.0, bounds.bottom() - 40.0 - 33.0, w, 33.0);
    ui.cv.fill_rrect(r, 8.0, argb(0xE8121213));
    ui.cv.text(&text, r, &st);
}

/// The colour is on the clipboard as HEX: the notice saying so (a click on it copies the RGB instead: `rgb_text`).
/// The shell paints the notice's icon in the colour itself.
pub fn picked(rgb: u32) -> Cmd {
    Cmd::Notice { glyph: "\u{EF3C}".into(), title: format!("{}  {}", hex(rgb), t("copied")), sub: format!("{} · {}", rgb_text(rgb), t("click to copy")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_read_back_and_stop_at_the_edges() {
        let s = Screen::sample(4, 3, |x, y| (x as u32) << 16 | (y as u32) << 8 | 0xFF00_0000);
        assert_eq!(s.rgb(2, 1), 0x020100);
        assert_eq!(s.rgb(-5, 99), 0x000200, "past an edge: the nearest pixel");
        assert_eq!(hex(0xFF8800), "#FF8800");
        assert_eq!(rgb_text(0xFF8800), "rgb(255, 136, 0)");
        assert_eq!(Screen { x0: 0, y0: 0, w: 0, h: 0, px: Vec::new() }.rgb(1, 1), 0);
    }

    #[test]
    fn the_card_stays_on_the_screen_it_samples() {
        let b = rect(0.0, 0.0, 1920.0, 1080.0);
        assert_eq!(card_at(pt(100.0, 100.0), b), pt(120.0, 120.0));
        let far = card_at(pt(1900.0, 1070.0), b);
        assert_eq!(far, pt(1900.0 - 20.0 - CARD_W, 1070.0 - 20.0 - CARD_H));
        // a second screen to the right: the card never crosses back onto the first
        let second = rect(1920.0, 0.0, 1280.0, 720.0);
        assert!(card_at(pt(1921.0, 5.0), second).x >= 1928.0);
    }
}
