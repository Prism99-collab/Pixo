//! The AI window and the notch own one conversation. Moving it never copies
//! a draft, restarts a model request, or gives two surfaces keyboard focus.
use super::*;
use crate::chat_panel::SharedChat;
use pixo_kit::{Cmd, Cx, Menu, Theme};
use pixo_ui::{pt, rect};

pub(super) struct Detached {
    shared: SharedChat,
    menu: Menu,
    cmds: Vec<Cmd>,
    bounds: String,
}
impl Detached {
    pub fn new(shared: SharedChat, s: &Settings) -> Self {
        Self {
            shared,
            menu: Default::default(),
            cmds: Vec::new(),
            bounds: s.ai_pop_bounds.clone(),
        }
    }
    pub fn placement(&self, work: RECT, dpi: f32) -> [i32; 4] {
        let w = work.right - work.left;
        let h = work.bottom - work.top;
        let vals: Vec<_> = self
            .bounds
            .split(',')
            .filter_map(|v| v.trim().parse::<i32>().ok())
            .map(|v| (v as f32 * dpi).round() as i32)
            .collect();
        let width = vals
            .get(2)
            .copied()
            .unwrap_or((520. * dpi) as i32)
            .max((380. * dpi) as i32)
            .min(w);
        let height = vals
            .get(3)
            .copied()
            .unwrap_or((560. * dpi) as i32)
            .max((300. * dpi) as i32)
            .min(h);
        let x = vals
            .first()
            .copied()
            .unwrap_or(work.left + (w - width) / 2)
            .clamp(work.left, work.right - width);
        let y = vals
            .get(1)
            .copied()
            .unwrap_or(work.top + (h - height) / 2)
            .clamp(work.top, work.bottom - height);
        [x, y, width, height]
    }
    pub fn draw(&mut self, ui: &mut Ui, s: &mut Settings, w: f32, h: f32) {
        let th = Theme::from_settings(s, pixo_core::time::local_now().hour);
        ui.cv.fill_rect(rect(0., 0., w, h), &th.body);
        let k = (w / 428.).min(h / 262.).min(1.).max(0.01);
        ui.push_zoom(k, pt(0., 0.));
        let area = rect(0., 0., w / k, h / k);
        self.menu.capture_wheel(ui);
        let mut panel = self.shared.borrow_mut();
        if !self.menu.is_open() && ui.take_key(27, false, false) && !panel.back() {
            self.cmds.push(Cmd::DockChat);
        }
        let mut cx = Cx {
            th: &th,
            settings: s,
            current: true,
            cmds: &mut self.cmds,
            menu: &mut self.menu,
        };
        let width = (area.w - 32.).min(780.);
        panel.draw(
            ui,
            &mut cx,
            rect((area.w - width) / 2., 10., width, area.h - 24.),
        );
        if std::mem::take(&mut panel.leave) {
            self.cmds.push(Cmd::DockChat);
        }
        self.menu.draw(ui, &th, area);
        ui.pop();
    }
}
impl Window {
    pub fn chat_commands(&mut self) -> Vec<Cmd> {
        self.chat
            .as_mut()
            .map(|chat| std::mem::take(&mut chat.cmds))
            .unwrap_or_default()
    }
    pub fn apply_topmost(&mut self, on: bool) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    pub fn remember(&self, s: &mut Settings) {
        unsafe {
            if IsIconic(self.hwnd).as_bool() || IsZoomed(self.hwnd).as_bool() {
                return;
            }
            let mut b = RECT::default();
            if GetWindowRect(self.hwnd, &mut b).is_ok() {
                let dpi = win::dpi_scale(self.hwnd);
                s.ai_pop_bounds = [b.left, b.top, b.right - b.left, b.bottom - b.top]
                    .map(|v| ((v as f32 / dpi).round() as i32).to_string())
                    .join(",");
            }
        }
    }
}
#[test]
fn chat_moves_between_windows_without_discarding_the_unsent_prompt() {
    win::init_com();
    let g = Gfx::new(true).unwrap();
    let off = g.offscreen(520, 560, 1.).unwrap();
    let mut s = Settings::default();
    let shared = SharedChat::default();
    assert!(shared.borrow_mut().prepare_draft("Unsent draft".into()));
    shared.borrow_mut().popped = true;
    let mut detached = Detached::new(shared.clone(), &s);
    let mut state = UiState::default();
    let mut input = Input::default();
    input.focused = true;
    // Esc clears the current text first, as in C#. Dock with the window button.
    input.mouse_in = true;
    input.mouse = pt(483., 530.);
    for i in 0..4 {
        input.pressed[0] = i == 2;
        input.down[0] = i == 2;
        input.released[0] = i == 3;
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64);
        detached.draw(&mut ui, &mut s, 520., 560.);
        off.end(&g, ui.end()).unwrap();
        if i == 1 {
            if let Some(dir) = std::env::var_os("PIXO_CHAT_WINDOW_RENDER") {
                off.save_png(
                    &g,
                    &std::path::PathBuf::from(dir).join("chat-window-review.png"),
                )
                .unwrap();
            }
        }
        input.end_frame();
    }
    assert!(detached.cmds.iter().any(|c| matches!(c, Cmd::DockChat)));
    drop(detached);
    shared.borrow_mut().popped = false;
    assert!(!shared.borrow_mut().prepare_draft("Do not overwrite".into()));
}

#[test]
fn restored_window_stays_on_screen() {
    let mut s = Settings::default();
    let work = RECT {
        left: 0,
        top: 0,
        right: 1366,
        bottom: 720,
    };
    s.ai_pop_bounds = "5000,-2000,520,560".into();
    let chat = Detached::new(Default::default(), &s);
    assert_eq!(chat.placement(work, 1.), [846, 0, 520, 560]);
    assert_eq!(chat.placement(work, 1.5), [586, 0, 780, 720]);
}
