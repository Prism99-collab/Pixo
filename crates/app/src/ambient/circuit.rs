//! Small signal traces in the gap under the clock. They are decorative,
//! never sampled readings. Keep them inside a 26 × 6 box at every scale.
use pixo_kit::pages;
use pixo_ui::{rgb, Color};

#[derive(Clone, Copy)]
pub(super) struct Circuit {
    pub ink: Color,
    pub path: &'static str,
}

pub(super) fn circuit(page: usize) -> Option<Circuit> {
    let (ink, path) = match page {
        // Leave the playback views' own animated colours alone.
        pages::HOME | pages::MUSIC => return None,
        pages::HARDWARE => (0x3fffd2, "M0 0 H6 L8 -2 L10 2 L13 -3 L16 0 H26"),
        pages::TOOLS => (0xffcb50, "M0 0 H4 M6 1 V-1 M10 1 V-2 M14 1 V-1 M18 1 V-2 M20 0 H26"),
        pages::CLIPBOARD => (0x46d8ff, "M0 0 H6 V-2 H14 V1 H9 M12 2 H19 V-1 H16 M21 0 H26"),
        pages::COLORS => (0xff7ce0, "M0 0 H4 L6 -2 H10 L12 0 H16 L18 2 H22 L24 0 H26"),
        pages::SETTINGS => (0x60e5fa, "M0 0 H26 M7 -1 V2 M13 -2 V1 M19 -1 V2"),
        pages::CALLS => (0x42f3b1, "M0 0 H5 M8 -1 V1 M11 -3 V3 M14 -1 V1 M17 -2 V2 M20 0 H26"),
        pages::FLOW => (0x60e6ff, "M0 0 H7 L9 -2 H15 L17 0 H26 M7 0 L9 2 H15 L17 0"),
        pages::SEARCH => (0x91beff, "M0 0 H7 M11 -2 H9 V2 H11 M15 -2 H17 V2 H15 M19 0 H26"),
        pages::TERMINAL => (0x5bffb5, "M0 0 H5 M8 -2 L11 0 L8 2 M13 2 H18 M20 0 H26"),
        pages::CONVERTER => (0x6cf2ff, "M0 0 H4 M6 -1 H18 L16 -3 M20 1 H8 L10 3 M22 0 H26"),
        pages::WEATHER => (0x78cfff, "M0 0 H4 L6 -2 H10 L12 0 H16 L18 -2 H22 L24 0 H26"),
        pages::AI_USAGE => (0xb7a2ff, "M0 0 H4 V-2 H8 V1 H12 V-2 H16 V1 H20 V0 H26"),
        pages::DOWNLOADS => (0xff78ad, "M0 0 H6 M9 -1 L13 2 L17 -1 M13 -3 V2 M20 0 H26"),
        pages::PHONE => (0x47f0f8, "M0 0 H6 M9 -2 L11 0 L9 2 M17 -2 L15 0 L17 2 M20 0 H26"),
        pages::TOOLBOX => (0xffb363, "M0 0 H6 M8 -2 L12 2 M13 -2 L17 2 M18 -2 L22 2 M24 0 H26"),
        pages::SALAT => (0x7af3ce, "M0 0 H8 L11 -2 H15 L18 0 H26 M11 2 H15"),
        pages::CLEANUP => (0x59f9c8, "M0 0 H5 M7 2 L10 -2 M12 2 L15 -2 M17 2 L20 -2 M22 0 H26"),
        pages::DESKS => (0x72beff, "M0 0 H5 M7 -2 H12 V2 H7 Z M15 -2 H20 V2 H15 Z M22 0 H26"),
        pages::AUDIO => (0xa693ff, "M0 0 H5 L7 -2 L10 2 L13 -2 L16 2 L19 -2 L21 0 H26"),
        pages::GAMING => (0xff5279, "M0 0 H6 M9 -2 L12 0 L9 2 M14 -2 L17 0 L14 2 M20 0 H26"),
        _ => return None,
    };
    Some(Circuit { ink: rgb(ink), path })
}

#[test]
fn every_non_music_panel_has_a_valid_bounded_trace() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    for page in 0..pages::COUNT {
        let trace = circuit(page);
        assert_eq!(trace.is_some(), !matches!(page, pages::HOME | pages::MUSIC));
        if let Some(trace) = trace {
            let bounds = g.path(trace.path).unwrap().bounds;
            assert!(bounds.x >= 0. && bounds.right() <= 26.);
            assert!(bounds.y >= -3. && bounds.bottom() <= 3.);
        }
    }
}
