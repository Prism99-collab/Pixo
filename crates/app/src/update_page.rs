//! Full-notch update sheet. This never replaces the user's saved page.
use crate::face::{self, Reactions};
use pixo_core::loc::{fmt, t};
use pixo_kit::{capsule, Theme, Tone};
use pixo_ui::{id, rect, rgb, Rect, TextStyle, Ui};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const HIGHLIGHTS: [(&str, &str, &str); 3] = [
    (
        "\u{E790}",
        "Your idle display",
        "Drag readings in Appearance → Idle to put them in order.",
    ),
    (
        "\u{E9D9}",
        "Control your PC from your phone",
        "Open Phone → Remote control for setup and pairing.",
    ),
    (
        "\u{E9D2}",
        "Back after fullscreen",
        "Pixo finds its place again when you leave a video or game.",
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Sheet {
    Welcome,
    Busy,
    Checking,
    Current,
    Offer(String, u64),
    Downloading(u8),
    Restarting,
    Failed,
}

pub enum Action {
    Dismiss,
    Install,
    Retry,
    Cancel,
}

impl Sheet {
    pub fn draw(
        &self,
        ui: &mut Ui,
        th: &Theme,
        panel: Rect,
        face: &mut Reactions,
        hat: &str,
    ) -> Option<Action> {
        let x = panel.x + 22.;
        let y = panel.y;
        let w = panel.w - 44.;
        let accent = th.accent.mix(th.ink, 0.32);
        let slot = rect(x - 8., y + 14., 42., 26.);
        let hit = ui.interact(id("update.face"), face::bounds(slot));
        face.interact(ui, &hit);
        face::draw(ui, th, slot, false, 0., hat, face);
        let version = match self {
            Self::Offer(v, _) => v.as_str(),
            _ => VERSION,
        };
        ui.cv.text(
            &format!("Pixo   /   {version}"),
            rect(x + 34., y + 14., w - 34., 26.),
            &th.title(12.).color(accent).middle(),
        );
        let title = match self {
            Self::Welcome => t("Welcome back to Pixo!"),
            Self::Offer(..) => t("A new version is ready"),
            Self::Busy => t("Finish your work first"),
            Self::Checking => t("Checking for updates…"),
            Self::Current => t("Pixo is up to date"),
            Self::Downloading(_) => t("Downloading your update"),
            Self::Restarting => t("Restarting Pixo…"),
            Self::Failed => t("The update couldn’t finish"),
        };
        ui.cv.text(
            &title,
            rect(x, y + 41., w, 32.),
            &th.title(21.).middle().trim(),
        );
        let primary = rect(x, y + 218., w, 34.);
        let escape = ui.take_key(pixo_ui::vk::ESCAPE, false, false);
        let button = |ui: &mut Ui, key: &str, r: Rect, label: &str, tone: Tone| {
            capsule(ui, th, id(key), r, &t(label), tone).clicked
        };
        if *self == Self::Welcome {
            let colors = [rgb(0x65E8C6), rgb(0x91B9FF), rgb(0xF6B2EB)];
            for (i, (icon, name, copy)) in HIGHLIGHTS.iter().enumerate() {
                let top = y + 80. + i as f32 * 44.;
                let c = if th.key == "mono" { th.ink } else { colors[i] };
                ui.cv.text(
                    icon,
                    rect(x, top, 26., 34.),
                    &TextStyle::icon(18., c).middle().center(),
                );
                ui.cv.text(
                    &t(name),
                    rect(x + 36., top, w - 36., 17.),
                    &th.title(12.5).middle().trim(),
                );
                ui.cv.text(
                    &t(copy),
                    rect(x + 36., top + 17., w - 36., 17.),
                    &th.text_dim(11.5).middle().trim(),
                );
            }
            return button(ui, "update.done", primary, "All caught up", Tone::Accent)
                .then_some(Action::Dismiss);
        }
        let (desc, detail) = match self {
            Self::Offer(_, bytes) => (
                fmt(
                    "Installed {0}   →   {1}   ·   {2} MB",
                    &[
                        &VERSION,
                        &version,
                        &format!("{:.1}", *bytes as f64 / 1_000_000.),
                    ],
                ),
                t("Finish any transfers first. Pixo will restart and keep your settings."),
            ),
            Self::Downloading(p) => (
                format!("{p}%"),
                t("Pixo will check the file before it restarts."),
            ),
            Self::Failed => (
                t("Your current version is still here."),
                t("Check your connection and try again."),
            ),
            Self::Busy => (
                t("Pixo is still busy."),
                t("Try again from Preferences when your task or call is done."),
            ),
            Self::Current => (t("You have the latest release."), String::new()),
            Self::Checking => (
                t("Looking for the latest release on GitHub."),
                String::new(),
            ),
            Self::Restarting => (
                t("The update was verified."),
                t("Pixo will reopen automatically."),
            ),
            Self::Welcome => unreachable!(),
        };
        ui.cv.text(
            &desc,
            rect(x, y + 87., w, 24.),
            &th.title(14.).color(accent).middle().trim(),
        );
        ui.cv
            .text(&detail, rect(x, y + 124., w, 60.), &th.text(13.).wrap());
        if let Self::Downloading(p) = self {
            ui.cv
                .fill_rrect(rect(x, y + 178., w, 5.), 2.5, th.surface(0.12));
            if *p > 0 {
                ui.cv
                    .fill_rrect(rect(x, y + 178., w * (*p as f32 / 100.), 5.), 2.5, accent);
            }
        }
        match self {
            Self::Offer(..) | Self::Failed => {
                let install = matches!(self, Self::Offer(..));
                if escape
                    || button(
                        ui,
                        "update.later",
                        primary.with_w(125.),
                        "Later",
                        Tone::Plain,
                    )
                {
                    return Some(Action::Dismiss);
                }
                if button(
                    ui,
                    if install {
                        "update.install"
                    } else {
                        "update.retry"
                    },
                    rect(x + 135., primary.y, w - 135., 34.),
                    if install {
                        "Install and restart"
                    } else {
                        "Try again"
                    },
                    Tone::Accent,
                ) {
                    return Some(if install {
                        Action::Install
                    } else {
                        Action::Retry
                    });
                }
            }
            Self::Checking | Self::Downloading(_) => {
                if escape || button(ui, "update.cancel", primary, "Cancel", Tone::Plain) {
                    return Some(Action::Cancel);
                }
            }
            Self::Current | Self::Busy => {
                if escape || button(ui, "update.close", primary, "Done", Tone::Accent) {
                    return Some(Action::Dismiss);
                }
            }
            _ => {}
        }
        None
    }
}

#[test]
fn welcome_notes_match_the_release() {
    assert_eq!(
        VERSION, "3.6.0",
        "Refresh the three welcome highlights before shipping"
    );
}
