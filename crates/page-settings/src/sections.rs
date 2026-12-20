//! In-notch destinations for the tray, Settings header and Calls shortcuts.
use pixo_core::{
    http,
    loc::{fmt, t},
    Wake,
};
use pixo_kit::{capsule, fill_shape, switch_row, Cmd, Cx, Tone};
use pixo_ui::{id, rect, EditStyle, Rect, Ui};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Section {
    Main,
    Appearance,
    Calls,
    Updates,
}
impl Section {
    pub(super) fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "updates" => Self::Updates,
            "calls" => Self::Calls,
            "appearance" => Self::Appearance,
            _ => Self::Main,
        }
    }
}

fn header(ui: &mut Ui, cx: &Cx, r: Rect, title: &str) -> bool {
    ui.cv.text(
        &t(title),
        rect(r.x + 72., r.y + 2., r.w - 144., 25.),
        &cx.th.title(13.).center().middle().trim(),
    );
    capsule(
        ui,
        cx.th,
        id("section.back"),
        rect(r.x, r.y + 2., 64., 25.),
        &t("Back"),
        Tone::Plain,
    )
    .clicked
}

fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
    let value = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(value)
}

fn release(bytes: &[u8]) -> Option<[u32; 3]> {
    let data: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if data["draft"] != false || data["prerelease"] != false {
        return None;
    }
    version(data["tag_name"].as_str()?)
}

pub fn check() -> Option<[u32; 3]> {
    let req =
        http::Request::get("https://api.github.com/repos/Prism99-collab/Pixo/releases/latest")
            .timeout(15000);
    let mut body = Vec::new();
    let res = http::send_stream(&req, &mut |chunk| {
        if body.len() + chunk.len() > 4 * 1024 * 1024 {
            return false;
        }
        body.extend_from_slice(chunk);
        true
    })
    .ok()?;
    if res.ok() {
        release(&body)
    } else {
        None
    }
}

#[derive(Default)]
pub(super) struct Updates {
    pending: Option<Receiver<Option<[u32; 3]>>>,
    status: Option<String>,
}

impl Updates {
    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, wake: &Wake) -> bool {
        let back = header(ui, cx, r, "Updates");
        let th = cx.th;
        const INSTALLED: &str = env!("CARGO_PKG_VERSION");
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                result => {
                    self.pending = None;
                    self.status = Some(match result.ok().flatten() {
                        None => t("Couldn't reach GitHub. Please try again."),
                        Some(v) if Some(v) > version(INSTALLED) => fmt(
                            "Pixo {0} is available",
                            &[&format!("{}.{}.{}", v[0], v[1], v[2])],
                        ),
                        Some(_) => t("Pixo is up to date"),
                    });
                }
            }
        }
        let panel = rect(r.x, r.y + 36., r.w, 100.);
        fill_shape(ui, th, panel, th.radius(12.), th.surface(0.1));
        let status = if self.pending.is_some() {
            t("Checking for updates…")
        } else {
            self.status
                .clone()
                .unwrap_or_else(|| t("Check for a new version"))
        };
        ui.cv.text(
            &status,
            rect(panel.x + 12., panel.y + 7., panel.w - 24., 22.),
            &th.title(14.).middle().trim(),
        );
        ui.cv.text(
            &fmt("Installed version {0}", &[&INSTALLED]),
            rect(panel.x + 12., panel.y + 31., panel.w - 24., 17.),
            &th.text_dim(11.).middle().trim(),
        );
        let action = rect(
            panel.x + 12.,
            panel.bottom() - 40.,
            (panel.w - 32.) / 2.,
            28.,
        );
        ui.push_disabled(self.pending.is_some());
        let clicked = capsule(
            ui,
            th,
            id("updates.check"),
            action,
            &t("Check now"),
            Tone::Accent,
        )
        .clicked;
        ui.pop();
        if clicked && self.pending.is_none() {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            let wake = wake.clone();
            let _ = std::thread::Builder::new()
                .name("pixo-release".into())
                .spawn(move || {
                    let _ = tx.send(check());
                    wake();
                });
            ui.animate();
        }
        if capsule(
            ui,
            th,
            id("updates.notes"),
            rect(action.right() + 8., action.y, action.w, action.h),
            &t("Release notes"),
            Tone::Plain,
        )
        .clicked
        {
            use windows::{
                core::w,
                Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
            };
            unsafe {
                let _ = ShellExecuteW(
                    None,
                    w!("open"),
                    w!("https://github.com/Prism99-collab/Pixo/releases/latest"),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
            }
        }
        if switch_row(
            ui,
            th,
            id("updates.alerts"),
            rect(r.x + 4., panel.bottom() + 8., r.w - 8., 36.),
            &t("Update alerts"),
            &t("Version and release alerts"),
            cx.settings.check_updates,
        ) {
            cx.settings.check_updates = !cx.settings.check_updates;
            crate::changed(cx);
        }
        back
    }
}

fn replies(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(12)
        .map(str::to_owned)
        .collect()
}

pub(super) fn calls(
    ui: &mut Ui,
    cx: &mut Cx,
    r: Rect,
    text: &mut String,
    typing: &mut bool,
) -> bool {
    let back = header(ui, cx, r, "Calls");
    let th = cx.th;
    let area = r.margin(0., 34., 0., 0.);
    let scroll = id("settings.calls.scroll");
    ui.scroll_begin(scroll, area);
    let width = area.w - 9.;
    ui.cv.text(
        &t("Quick replies"),
        rect(area.x, area.y, width, 18.),
        &th.title(12.).middle(),
    );
    ui.cv.text(
        &t("One per line. A click copies it and opens the call's chat."),
        rect(area.x, area.y + 19., width, 16.),
        &th.text_dim(10.5).middle().trim(),
    );
    let field = rect(area.x, area.y + 39., width, 110.);
    fill_shape(ui, th, field, th.radius(10.), th.surface(0.13));
    let ed = ui.edit(
        id("settings.replies"),
        field.inset(8.),
        text,
        &EditStyle::new(th.text(12.)).multiline(false),
    );
    if ed.focused != *typing && cx.current {
        *typing = ed.focused;
        cx.cmds.push(Cmd::WantKeyboard(*typing));
        cx.cmds.push(Cmd::HoldOpen(*typing));
    }
    if ed.changed {
        cx.settings.call_replies = replies(text);
        crate::changed(cx);
    }
    let mut y = field.bottom() + 8.;
    let s = &mut *cx.settings;
    let mut dirty = false;
    for (key, label, on) in [
        ("open", "Open on the Calls page", &mut s.calls_open_on_call),
        (
            "buttons",
            "Answer and end calls from the notch",
            &mut s.call_buttons,
        ),
        ("shortcuts", "Call app shortcuts", &mut s.call_shortcuts),
        ("warn", "Warn when I talk muted", &mut s.muted_talk_warning),
        (
            "pause",
            "Pause music when a call starts",
            &mut s.call_pause_music,
        ),
        (
            "quiet",
            "Quiet other apps during calls",
            &mut s.call_quiet_others,
        ),
        ("focus", "Focus during calls", &mut s.call_focus),
        ("history", "Call history", &mut s.call_history),
    ] {
        if switch_row(
            ui,
            th,
            id(key),
            rect(area.x, y, width, 30.),
            &t(label),
            "",
            *on,
        ) {
            *on = !*on;
            dirty = true;
        }
        y += 32.;
    }
    ui.cv.text(
        &t("Quiet others to"),
        rect(area.x, y, width - 190., 28.),
        &th.text(11.5).middle().trim(),
    );
    let values = [10, 25, 40];
    let selected = values
        .iter()
        .position(|v| *v == s.call_quiet_level)
        .unwrap_or(1);
    if let Some(i) = pixo_kit::segment(
        ui,
        th,
        id("calls.level"),
        rect(area.x + width - 184., y, 184., 28.),
        &["10%", "25%", "40%"],
        selected,
    ) {
        s.call_quiet_level = values[i];
        dirty = true;
    }
    if dirty {
        crate::changed(cx);
    }
    ui.scroll_end(scroll, area, y - area.y + 33., &th.faint.into());
    back
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_stable_numeric_releases_are_compared() {
        assert_eq!(
            release(br#"{"tag_name":"v3.10.0","draft":false,"prerelease":false}"#),
            Some([3, 10, 0])
        );
        assert!(version("3.10.0") > version("3.9.1"));
        assert!(version("v3.0.0-rc").is_none());
        assert!(release(br#"{"tag_name":"v4.0.0","draft":false,"prerelease":true}"#).is_none());
    }
    #[test]
    fn replies_trim_and_obey_the_original_limit() {
        assert_eq!(replies(" Yes \r\n\n No "), ["Yes", "No"]);
        assert_eq!(replies(&"x\n".repeat(18)).len(), 12);
    }
}
