//! Desks uses optional Windows hotkeys. Leave other apps' bindings alone.
use super::Notch;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};

const FIRST: usize = 0x4E20;
const SLOTS: usize = 3;

#[derive(Default)]
pub(super) struct Bindings {
    enabled: bool,
    held: u8,
}

impl Bindings {
    pub(super) fn conflicts(&self) -> u8 {
        if self.enabled {
            (!self.held) & ((1 << SLOTS) - 1)
        } else {
            0
        }
    }

    pub(super) fn slot(&self, id: usize) -> Option<usize> {
        let index = id.checked_sub(FIRST)?;
        (index < SLOTS && self.held & (1 << index) != 0).then_some(index)
    }

    fn sync(&mut self, hwnd: HWND, enable: bool) {
        if self.enabled == enable {
            return;
        }
        self.enabled = enable;
        for i in 0..SLOTS {
            let id = (FIRST + i) as i32;
            if enable {
                let mods = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
                if unsafe { RegisterHotKey(Some(hwnd), id, mods, b'1' as u32 + i as u32) }.is_ok() {
                    self.held |= 1 << i;
                }
            } else if self.held & (1 << i) != 0 {
                let _ = unsafe { UnregisterHotKey(Some(hwnd), id) };
                self.held &= !(1 << i);
            }
        }
    }
}

impl Notch {
    pub(super) fn bind_desks(&mut self) {
        let s = &self.view.settings;
        let enable = s.desks_hotkeys
            && !s.locked
            && !self.session_locked
            && !s.hidden_pages.contains(&(pixo_kit::pages::DESKS as i32))
            && !pixo_core::paths::is_test_copy();
        self.desk_keys.sync(self.hwnd, enable);
    }
}

#[test]
fn only_owned_shortcuts_can_restore_a_layout() {
    let keys = Bindings {
        enabled: true,
        held: 0b101,
    };
    assert_eq!(keys.conflicts(), 0b010);
    assert_eq!(keys.slot(FIRST - 1), None);
    assert_eq!(keys.slot(FIRST), Some(0));
    assert_eq!(keys.slot(FIRST + 1), None);
    assert_eq!(keys.slot(FIRST + 2), Some(2));
    assert_eq!(keys.slot(usize::MAX), None);
    assert_eq!(Bindings::default().conflicts(), 0);
}
