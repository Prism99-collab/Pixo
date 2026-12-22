//! User-assigned shortcuts use Windows registrations only. No keyboard hook.
use pixo_core::settings::Settings;
use pixo_kit::pages;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT,
};

const FIRST: usize = 0x4F00;
const PROBE: i32 = 0x4EFF;
pub const MODIFIERS: [&str; 4] = [
    "Ctrl + Alt",
    "Ctrl + Shift",
    "Alt + Shift",
    "Ctrl + Alt + Shift",
];
pub const KEYS: [&str; 47] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S",
    "T", "U", "V", "W", "X", "Y", "Z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "F1",
    "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Chord {
    pub modifiers: usize,
    pub key: usize,
}

impl Chord {
    pub fn parse(text: &str) -> Option<Self> {
        let (mods, key) = text.rsplit_once(" + ")?;
        Some(Self {
            modifiers: MODIFIERS.iter().position(|&m| m == mods)?,
            key: KEYS.iter().position(|&k| k == key)?,
        })
    }

    pub fn label(self) -> String {
        format!("{} + {}", MODIFIERS[self.modifiers], KEYS[self.key])
    }

    pub fn key_index(vk: u16) -> Option<usize> {
        match vk {
            65..=90 => Some((vk - 65) as usize),
            48..=57 => Some((vk - 48 + 26) as usize),
            112..=122 => Some((vk - 112 + 36) as usize),
            _ => None,
        }
    }

    fn vk(self) -> u32 {
        if self.key < 36 {
            KEYS[self.key].as_bytes()[0] as u32
        } else {
            112 + (self.key - 36) as u32
        }
    }

    fn mods(self) -> HOT_KEY_MODIFIERS {
        match self.modifiers {
            0 => MOD_CONTROL | MOD_ALT,
            1 => MOD_CONTROL | MOD_SHIFT,
            2 => MOD_ALT | MOD_SHIFT,
            _ => MOD_CONTROL | MOD_ALT | MOD_SHIFT,
        }
    }

    pub fn reserved(self) -> bool {
        self.modifiers == 3 && (49..=51).contains(&self.vk())
    }

    pub fn available(self) -> bool {
        if self.reserved() {
            return false;
        }
        if pixo_core::paths::is_test_copy() {
            return true;
        }
        // Probe on this thread before replacing any live assignment.
        unsafe {
            RegisterHotKey(None, PROBE, self.mods() | MOD_NOREPEAT, self.vk()).is_ok()
                && UnregisterHotKey(None, PROBE).is_ok()
        }
    }
}

pub fn visible(s: &Settings, page: usize) -> bool {
    page < pages::COUNT
        && (matches!(page, pages::HOME | pages::SETTINGS)
            || !s.hidden_pages.contains(&(page as i32)))
}

#[derive(Default)]
pub struct Bindings {
    held: [Option<Chord>; pages::COUNT],
    pub conflicts: u32,
}

impl Bindings {
    pub fn sync(&mut self, hwnd: HWND, s: &Settings, session_locked: bool) {
        let enabled = !s.locked && !session_locked && !pixo_core::paths::is_test_copy();
        self.update(s, enabled, |page, chord| {
            let id = (FIRST + page) as i32;
            unsafe {
                match chord {
                    Some(c) => {
                        RegisterHotKey(Some(hwnd), id, c.mods() | MOD_NOREPEAT, c.vk()).is_ok()
                    }
                    None => UnregisterHotKey(Some(hwnd), id).is_ok(),
                }
            }
        });
    }

    fn update(
        &mut self,
        s: &Settings,
        enabled: bool,
        mut register: impl FnMut(usize, Option<Chord>) -> bool,
    ) {
        self.conflicts = 0;
        let mut desired = [None; pages::COUNT];
        if enabled {
            for (&page, text) in &s.page_hotkeys {
                if !visible(s, page) {
                    continue;
                }
                desired[page] = Chord::parse(text).filter(|c| !c.reserved());
                if desired[page].is_none() {
                    self.conflicts |= 1 << page;
                }
            }
        }
        // Release changed assignments first. Unrelated settings changes
        // leave active registrations in place.
        for (page, held) in self.held.iter_mut().enumerate() {
            if held.is_some() && *held != desired[page] {
                register(page, None);
                *held = None;
            }
        }
        for (page, want) in desired.into_iter().enumerate() {
            if want.is_some() && self.held[page].is_none() {
                if register(page, want) {
                    self.held[page] = want;
                } else {
                    self.conflicts |= 1 << page;
                }
            }
        }
    }

    pub fn target(&self, id: usize, data: isize) -> Option<usize> {
        let page = id.checked_sub(FIRST)?;
        let chord = (*self.held.get(page)?)?;
        // A queued WM_HOTKEY may belong to an older assignment.
        let key = (data as u32) >> 16;
        let mods = data as u32 & 0xf;
        (key == chord.vk() && mods == chord.mods().0).then_some(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_shortcuts_round_trip_and_avoid_existing_bindings() {
        for modifiers in 0..MODIFIERS.len() {
            for key in 0..KEYS.len() {
                let c = Chord { modifiers, key };
                assert_eq!(Chord::parse(&c.label()), Some(c));
                assert_eq!(Chord::key_index(c.vk() as u16), Some(key));
                assert_eq!(
                    c.reserved(),
                    modifiers == 3 && matches!(KEYS[key], "1" | "2" | "3")
                );
            }
        }
        for bad in [
            "Alt + Space",
            "Win + Alt + N",
            "Ctrl + Alt + Backspace",
            "Ctrl + Alt + F12",
            "A",
        ] {
            assert!(Chord::parse(bad).is_none());
        }
    }

    #[test]
    fn page_shortcuts_only_route_live_visible_assignments() {
        let mut s = Settings::default();
        s.page_hotkeys.insert(pages::MUSIC, "Ctrl + Alt + M".into());
        s.page_hotkeys.insert(pages::FLOW, "Ctrl + Alt + F".into());
        s.page_hotkeys
            .insert(pages::HOME, "Ctrl + Alt + Shift + 1".into());
        s.page_hotkeys.insert(999, "Ctrl + Alt + Z".into());
        let mut b = Bindings::default();
        b.update(&s, true, |p, _| p != pages::FLOW);
        assert_eq!(b.conflicts, (1 << pages::FLOW) | (1 << pages::HOME));
        let music = FIRST + pages::MUSIC;
        let event = (77 << 16) | 3;
        assert_eq!(b.target(music, event), Some(pages::MUSIC));
        assert_eq!(b.target(FIRST + pages::FLOW, (70 << 16) | 3), None);
        assert_eq!(b.target(usize::MAX, event), None);
        s.page_hotkeys.insert(pages::MUSIC, "Ctrl + Alt + N".into());
        b.update(&s, true, |_, _| true);
        assert_eq!(b.target(music, event), None);
        assert_eq!(b.target(music, event + (1 << 16)), Some(pages::MUSIC));
        s.hidden_pages.push(pages::MUSIC as i32);
        b.update(&s, true, |_, _| true);
        assert_eq!(b.target(music, event + (1 << 16)), None);
        b.update(&s, false, |_, _| true);
        assert!(b.held.iter().all(Option::is_none));
        s.hidden_pages.clear();
        b.update(&s, true, |_, _| true);
        assert_eq!(b.target(music, event + (1 << 16)), Some(pages::MUSIC));
        s.page_hotkeys.clear();
        b.update(&s, true, |_, _| true);
        assert!(b.held.iter().all(Option::is_none));
    }
}
