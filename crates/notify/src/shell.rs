//! Small shell helpers: hiding Pixo's windows from screen captures, Windows' own "Show desktop icons", where the
//! notch sits on a display (pure arithmetic), and the colour of what's on screen.

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, IsWindowVisible, PostMessageW, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_COMMAND};

// ───────────────────────────── hide from screen sharing (Pixo 2's CaptureGuard) ─────────────────────────────

/// "Hide Pixo from screen sharing" for one window (call it for every window Pixo makes, as it is made, and for all of
/// them when the setting changes): it is left out of screen captures, so Teams, Zoom, Discord, OBS and screenshots
/// see what is under it, while you still see it. Windows 10 2004 and later; `Err` says why it couldn't (an older
/// Windows: the switch then does nothing). Instant.
pub fn hide_from_capture(hwnd: isize, on: bool) -> Result<(), String> {
    unsafe { SetWindowDisplayAffinity(HWND(hwnd as *mut _), if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) }.map_err(|e| e.message())
}

// ───────────────────────────── desktop icons (Pixo 2's DesktopIcons) ─────────────────────────────

// The desktop's icon view lives under "Progman", or under a "WorkerW" window when a wallpaper slideshow or wallpaper
// app is on.
fn desktop_view() -> Option<HWND> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok();
        if let Ok(view) = FindWindowExW(progman, None, w!("SHELLDLL_DefView"), None) {
            return Some(view);
        }
        let mut worker = None;
        while let Ok(next) = FindWindowExW(None, worker, w!("WorkerW"), None) {
            if let Ok(view) = FindWindowExW(Some(next), None, w!("SHELLDLL_DefView"), None) {
                return Some(view);
            }
            worker = Some(next);
        }
        None
    }
}

/// Are the desktop's icons shown? `None` when this PC has no Explorer desktop to switch (another shell): hide the
/// button then. Instant.
pub fn desktop_icons_shown() -> Option<bool> {
    let list = unsafe { FindWindowExW(Some(desktop_view()?), None, w!("SysListView32"), None) }.ok()?;
    Some(unsafe { IsWindowVisible(list) }.as_bool())
}

/// Shows the desktop's icons if hidden, hides them if shown: Windows' own "Show desktop icons" (the same command
/// Explorer runs, so it stays after a restart and the desktop's right-click menu agrees). `false` when there's no
/// desktop to switch. Instant (posted: never waits on Explorer).
pub fn toggle_desktop_icons() -> bool {
    const TOGGLE_DESKTOP_ICONS: usize = 0x7402;
    desktop_view().is_some_and(|view| unsafe { PostMessageW(Some(view), WM_COMMAND, WPARAM(TOGGLE_DESKTOP_ICONS), LPARAM(0)) }.is_ok())
}

// ───────────────────────────── where the notch sits (Pixo 2's DisplayPlacement) ─────────────────────────────

/// The display choice that means "the one with the window in front".
pub const FOLLOW: &str = "active";

/// The display to sit on: the saved choice when it's connected (the saved choice itself is kept as it is when its
/// display is unplugged), the active one for [`FOLLOW`], else the primary. Instant.
pub fn resolve_display<'a>(choice: &str, connected: &[&'a str], primary: &'a str, active: Option<&str>) -> &'a str {
    let desired = if choice == FOLLOW { active } else { Some(choice) };
    connected.iter().copied().find(|name| Some(*name) == desired).unwrap_or(primary)
}

// C#'s Math.Round: halves go to the even neighbour
fn round(x: f64) -> i32 {
    x.round_ties_even() as i32
}

/// The window's left edge on a display starting at `origin` and `width` wide: `position` −1 is the display's left
/// edge, 0 the middle, 1 the right edge (a window wider than the display is centred). Instant.
pub fn left(origin: i32, width: i32, window: i32, position: f64) -> i32 {
    let fraction = if position.is_finite() { position.clamp(-1.0, 1.0) } else { 0.0 };
    origin + round((width - window) as f64 * if width < window { 0.5 } else { (1.0 + fraction) / 2.0 })
}

/// The window's frame in physical pixels on a display (`left`, `top`, `width` of the display; the window's size in
/// 96-dpi units): `(left, top, width, height, scale)`. Instant.
pub fn frame(display_left: i32, top: i32, width: i32, window_width: f64, window_height: f64, position: f64, dpi: u32) -> (i32, i32, i32, i32, f64) {
    let scale = if dpi >= 96 { dpi as f64 / 96.0 } else { 1.0 };
    let (w, h) = (round(window_width * scale).max(1), round(window_height * scale).max(1));
    (left(display_left, width, w, position), top, w, h, scale)
}

/// Is the point inside the rectangle (its right and bottom edges are outside)? Instant.
pub fn contains(x: i32, y: i32, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    x >= left && x < right && y >= top && y < bottom
}

// ───────────────────────────── the colour of the screen (Pixo 2's ScreenColor) ─────────────────────────────

/// A screen rectangle, in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

const W: usize = 48;
const H: usize = 27;

/// What a colourless app (white page, dark editor) glows with.
pub const NEUTRAL: (u8, u8, u8) = (0xB8, 0xBC, 0xC6);

/// The representative colour (r, g, b) of `area`, ignoring `skip` (the notch: its black would darken everything): a
/// tiny, smoothed copy of the area (48 × 27 cells, made by the graphics driver), averaged with a preference for vivid
/// tones so a page's accent shows through its white background. `None`: too small an area, or the screen can't be
/// read. **May block** a few milliseconds: fine off the UI thread, not for every frame.
pub fn sample_screen(area: Area, skip: Area) -> Option<(u8, u8, u8)> {
    let (aw, ah) = (area.right - area.left, area.bottom - area.top);
    if aw < 32 || ah < 32 {
        return None;
    }
    let mut px = [0u8; W * H * 4];
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, W as i32, H as i32);
        let old = SelectObject(mem, bmp.into());
        SetStretchBltMode(mem, HALFTONE); // each cell is the average of its pixels
        let _ = SetBrushOrgEx(mem, 0, 0, None);
        let copied = StretchBlt(mem, 0, 0, W as i32, H as i32, Some(screen), area.left, area.top, aw, ah, SRCCOPY).as_bool();
        SelectObject(mem, old);
        let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: W as i32, biHeight: -(H as i32), biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let read = copied && GetDIBits(mem, bmp, 0, H as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) != 0;
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if !read {
            return None;
        }
    }
    average(&px, area, skip)
}

fn average(px: &[u8], area: Area, skip: Area) -> Option<(u8, u8, u8)> {
    let (aw, ah) = ((area.right - area.left) as f64, (area.bottom - area.top) as f64);
    // (C# divided whole numbers here: the margin around the notch is in whole pixels)
    let (cell_w, cell_h) = ((aw as i32 / W as i32) as f64, (ah as i32 / H as i32) as f64);
    let (mut r, mut g, mut b, mut total) = (0.0, 0.0, 0.0, 0.0);
    for y in 0..H {
        for x in 0..W {
            // leave out cells that overlap the notch
            let (sx, sy) = (area.left as f64 + (x as f64 + 0.5) * aw / W as f64, area.top as f64 + (y as f64 + 0.5) * ah / H as f64);
            if sx >= skip.left as f64 - cell_w && sx <= skip.right as f64 + cell_w && sy >= skip.top as f64 && sy <= skip.bottom as f64 + cell_h {
                continue;
            }
            let i = (y * W + x) * 4;
            let (bb, gg, rr) = (px[i] as f64, px[i + 1] as f64, px[i + 2] as f64);
            let (max, min) = (rr.max(gg).max(bb), rr.min(gg).min(bb));
            let sat = if max <= 0.0 { 0.0 } else { (max - min) / max };
            // vivid cells count much more: a green button outweighs a page of white
            let weight = 0.12 + sat * sat * 3.0 * (0.35 + max / 255.0);
            (r, g, b, total) = (r + rr * weight, g + gg * weight, b + bb * weight, total + weight);
        }
    }
    (total > 0.0).then(|| ((r / total) as u8, (g / total) as u8, (b / total) as u8))
}

/// A colour that glows on black: same hue, lifted to a lit, saturated tone. Near-greys stay a soft neutral (a white
/// page gives a gentle silver, not a fake colour). Instant.
pub fn glow(c: (u8, u8, u8)) -> (u8, u8, u8) {
    let (r, g, b) = (c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d < 0.06 {
        return NEUTRAL; // a white, grey or dark app: soft silver
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    from_hsl(h, s.max(0.45).clamp(0.0, 0.95), 0.58)
}

fn from_hsl(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0) as u8
    };
    (hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_display_choice() {
        let connected = ["DISPLAY1", "DISPLAY2"];
        assert_eq!(resolve_display("DISPLAY2", &connected, "DISPLAY1", None), "DISPLAY2");
        assert_eq!(resolve_display("DISPLAY3", &connected, "DISPLAY1", Some("DISPLAY2")), "DISPLAY1", "unplugged: the primary");
        assert_eq!(resolve_display(FOLLOW, &connected, "DISPLAY1", Some("DISPLAY2")), "DISPLAY2");
        assert_eq!(resolve_display(FOLLOW, &connected, "DISPLAY1", None), "DISPLAY1");
        assert_eq!(resolve_display(FOLLOW, &connected, "DISPLAY1", Some("DISPLAY9")), "DISPLAY1");
    }

    #[test]
    fn the_notch_s_place_on_a_display() {
        assert_eq!(left(0, 1920, 440, 0.0), 740);
        assert_eq!(left(0, 1920, 440, -1.0), 0);
        assert_eq!(left(0, 1920, 440, 1.0), 1480);
        assert_eq!(left(0, 1920, 440, 7.0), 1480, "kept on the display");
        assert_eq!(left(0, 1920, 440, f64::NAN), 740);
        assert_eq!(left(-1920, 1920, 440, 0.0), -1180);
        assert_eq!(left(100, 300, 440, 1.0), 30, "wider than the display: centred");
        // halves go to the even pixel, as in Pixo 2
        assert_eq!((left(0, 445, 440, 0.0), left(0, 447, 440, 0.0), left(0, 441, 440, 0.0)), (2, 4, 0));
        // a display to the left of and above the main one
        assert_eq!(frame(-1920, -1080, 1920, 440.0, 272.0, 0.0, 96), (-1180, -1080, 440, 272, 1.0));
        assert_eq!(frame(-1920, -1080, 1920, 440.0, 272.0, 0.0, 144), (-1290, -1080, 660, 408, 1.5));
        assert_eq!(frame(0, 0, 2560, 440.0, 272.0, 1.0, 120), (2010, 0, 550, 340, 1.25));
        assert_eq!(frame(0, 0, 1920, 440.0, 272.0, 0.0, 0), (740, 0, 440, 272, 1.0), "an unknown dpi is 96");
        assert_eq!(frame(0, 0, 1920, 0.0, 0.2, 0.0, 96).2, 1);
        assert_eq!(frame(0, 0, 1920, 440.5, 272.5, 0.0, 96), (740, 0, 440, 272, 1.0));
        assert!(contains(0, 0, 0, 0, 10, 10) && contains(9, 9, 0, 0, 10, 10));
        assert!(!contains(10, 5, 0, 0, 10, 10) && !contains(5, 10, 0, 0, 10, 10) && !contains(-1, 5, 0, 0, 10, 10));
    }

    #[test]
    fn the_screen_s_colour() {
        let area = Area { left: 0, top: 0, right: 1920, bottom: 1080 };
        let fill = |b: u8, g: u8, r: u8| [b, g, r, 255].repeat(W * H);
        let white = |c: Option<(u8, u8, u8)>| c.is_some_and(|(r, g, b)| r >= 254 && g >= 254 && b >= 254);
        assert!(white(average(&fill(255, 255, 255), area, Area::default())));
        // a white page with a green band: the green shows through
        let mut page = fill(255, 255, 255);
        for cell in page.chunks_mut(4).take(W * 3) {
            cell.copy_from_slice(&[40, 200, 30, 255]);
        }
        let (r, g, b) = average(&page, area, Area::default()).unwrap();
        assert!(g > r + 40 && g > b + 40, "{r} {g} {b}");
        // the same band under the notch is left out
        assert!(white(average(&page, area, Area { left: 0, top: 0, right: 1920, bottom: 100 })));
        assert_eq!(average(&page, area, area), None);
        assert_eq!(sample_screen(Area { left: 0, top: 0, right: 10, bottom: 10 }, Area::default()), None);

        assert_eq!(glow((250, 250, 250)), NEUTRAL);
        assert_eq!(glow((20, 20, 24)), NEUTRAL);
        let (r, g, b) = glow((10, 60, 20));
        assert!(g > 150 && g > r && g > b, "a dark green glows green: {r} {g} {b}");
        assert_eq!(glow((255, 0, 0)), from_hsl(0.0, 0.95, 0.58));
        assert_eq!(from_hsl(0.0, 1.0, 0.5), (255, 0, 0));
    }

    #[test]
    fn the_desktop_is_only_looked_at() {
        // (read only: the icons are never switched by a test)
        let shown = desktop_icons_shown();
        assert_eq!(shown, desktop_icons_shown());
        assert!(hide_from_capture(0, false).is_err(), "no window: an error, not a crash");
    }
}
