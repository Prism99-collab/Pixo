//! An explicit attachment action. Never persist the desktop or submit it automatically.
use pixo_page_settings::loupe::Screen;
use pixo_tools::shelf_transfer::Picture;
use windows::{
    core::w,
    Win32::{Foundation::HWND, UI::WindowsAndMessaging::*},
};

struct Excluded(Vec<HWND>);
impl Drop for Excluded {
    fn drop(&mut self) {
        for &hwnd in &self.0 {
            unsafe {
                let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
            }
        }
    }
}

pub(super) fn capture() -> Option<Picture> {
    let mut guard = Excluded(Vec::new());
    unsafe {
        for class in [w!("Pixo3Notch"), w!("Pixo3Chat"), w!("Pixo3Preferences")] {
            let Ok(hwnd) = FindWindowW(class, None) else {
                continue;
            };
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != std::process::id() || !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            let mut affinity = 0;
            GetWindowDisplayAffinity(hwnd, &mut affinity).ok()?;
            if affinity == 0 {
                SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).ok()?;
                guard.0.push(hwnd);
            }
        }
        let _ = windows::Win32::Graphics::Dwm::DwmFlush();
    }
    let screen = Screen::primary()?;
    drop(guard);
    Some(picture(screen))
}

fn picture(screen: Screen) -> Picture {
    let mut bgra = Vec::with_capacity(screen.px.len() * 4);
    for pixel in screen.px {
        bgra.extend_from_slice(&(pixel | 0xff000000).to_le_bytes());
    }
    Picture {
        width: screen.w as u32,
        height: screen.h as u32,
        bgra,
    }
}

#[test]
fn primary_capture_keeps_rgb_order_and_bounds_portrait_size() {
    let img = picture(Screen::sample(640, 2560, |_, _| 0x123456));
    assert_eq!(&img.bgra[..4], &[0x56, 0x34, 0x12, 255]);
    let bytes = pixo_tools::clipboard::chat_picture(&img).unwrap();
    assert_eq!(&bytes[16..20], &320u32.to_be_bytes());
    assert_eq!(&bytes[20..24], &1280u32.to_be_bytes());
}
