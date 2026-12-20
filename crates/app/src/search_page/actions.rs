use super::*;
use pixo_search::launcher::Kind;
use std::{path::Path, process::Command};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Open,
    Switch,
    Close,
    Admin,
    OpenWith,
    Reveal,
    CopyPath,
    CopyItem,
    Terminal,
    Frequent,
}

pub(super) struct Actions {
    entry: Entry,
    path: Option<String>,
    list: Vec<(Op, &'static str, &'static str)>,
    cursor: usize,
    first: usize,
    failed: bool,
}

pub(super) fn supported(e: &Entry) -> bool {
    e.kind == Kind::App
        || matches!(e.kind, Kind::File | Kind::Folder) && Path::new(&e.target).is_absolute()
}

pub(super) fn reveal(path: &str) -> bool {
    Path::new(path).is_absolute()
        && Command::new("explorer.exe")
            .args(["/select,", path])
            .spawn()
            .is_ok()
}

fn executable(p: &str) -> bool {
    let path = Path::new(p);
    path.is_absolute()
        && !p.starts_with('\\')
        && !p.contains('\0')
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
}

fn elevate(path: &str) -> bool {
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    if !executable(path) || !Path::new(path).is_file() {
        return false;
    }
    let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}

impl Actions {
    pub(super) fn new(e: &Entry, hidden: bool) -> Self {
        let path = e.local_path();
        let running = e.kind == Kind::App
            && path
                .as_deref()
                .is_some_and(|p| executable(p) && pixo_page_home::has_window(p));
        let mut list = vec![];
        use Op::*;
        if running {
            list.push((Switch, "Switch to it", "\u{E8A7}"));
        }
        list.push((
            Open,
            if running { "Open a new one" } else { "Open" },
            "\u{E8A7}",
        ));
        if let Some(p) = path.as_deref() {
            let link = p.to_ascii_lowercase().ends_with(".lnk");
            if executable(p) {
                list.push((Admin, "Run as administrator", "\u{E7EF}"));
            }
            if e.kind == Kind::File && !link {
                list.push((OpenWith, "Open with…", "\u{E7AC}"));
            }
            list.push((Reveal, "Show in folder", "\u{E838}"));
            list.push((CopyPath, "Copy the path", "\u{E8C8}"));
            if e.kind != Kind::App && !link {
                list.push((
                    CopyItem,
                    if e.kind == Kind::Folder {
                        "Copy the folder"
                    } else {
                        "Copy the file"
                    },
                    "\u{E8C8}",
                ));
            }
            if e.kind == Kind::Folder {
                list.push((Terminal, "Open a terminal here", "\u{E756}"));
            }
        }
        if e.kind == Kind::App {
            list.push((
                Frequent,
                if hidden {
                    "Show in Frequent"
                } else {
                    "Keep out of Frequent"
                },
                "\u{E718}",
            ));
        }
        if running {
            list.push((Close, "Close app windows", "\u{E711}"));
        }
        Self {
            entry: e.clone(),
            path,
            list,
            cursor: 0,
            first: 0,
            failed: false,
        }
    }
}

impl SearchPage {
    pub(super) fn actions_view(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let a = self.actions.as_mut().unwrap();
        let th = cx.th;
        let back = pixo_kit::circle_button(
            ui,
            th,
            id("results.back"),
            rect(r.x, r.y, 30., 30.),
            "\u{E72B}",
            14.,
        );
        if back.clicked
            || ui.take_key(37, false, false)
            || ui.take_key(8, false, false)
            || ui.take_key(27, false, false)
        {
            self.actions = None;
            self.focus_next = true;
            ui.animate();
            return;
        }
        let path = a.path.as_deref().unwrap_or(&a.entry.target);
        let header = rect(r.x + 38., r.y, 356., 36.);
        ui.cv.text(
            &a.entry.name,
            rect(header.x, r.y, header.w, 17.),
            &th.text(12.).trim(),
        );
        let sub = if a.failed {
            t("Action cancelled or unavailable")
        } else {
            compact(path, 58)
        };
        ui.cv.text(
            &sub,
            rect(header.x, r.y + 17., header.w, 16.),
            &th.text_dim(10.).trim(),
        );
        let h = ui.interact(id("results.path"), header);
        ui.tip(&h, header, path);
        let wheel = ui.wheel_over(r);
        let last = a.list.len() - 1;
        if ui.take_key(38, false, false) || wheel > 0. {
            a.cursor = a.cursor.saturating_sub(1);
        }
        if ui.take_key(40, false, false) || wheel < 0. {
            a.cursor = (a.cursor + 1).min(last);
        }
        if ui.take_key(36, false, false) || ui.take_key(33, false, false) {
            a.cursor = 0;
        }
        if ui.take_key(35, false, false) || ui.take_key(34, false, false) {
            a.cursor = last;
        }
        a.first = a.first.min(a.cursor).max(a.cursor.saturating_sub(4));
        let mut run = ui.take_key(13, false, false);
        for (i, &(op, label, glyph)) in a.list.iter().enumerate().skip(a.first).take(5) {
            let b = rect(r.x, r.y + 38. + 26. * (i - a.first) as f32, r.w, 25.);
            if i == a.cursor {
                fill_shape(ui, th, b, 6., th.accent.a(0.16));
            }
            if row_button(ui, th, id("results.op") + i as u64, b).clicked {
                a.cursor = i;
                run = true;
            }
            ui.cv.text(
                glyph,
                rect(b.x, b.y, 32., b.h),
                &th.icon(13.).center().middle(),
            );
            ui.cv.text(
                &t(label),
                rect(b.x + 34., b.y, 229., b.h),
                &th.text(12.).middle().trim(),
            );
            let hint = match op {
                Op::Admin => "Windows asks first",
                Op::CopyItem => "Ctrl+C",
                Op::CopyPath => "Ctrl+Shift+C",
                Op::Reveal => "Ctrl+Enter",
                _ if i == a.cursor => "Enter",
                _ => "",
            };
            ui.cv.text(
                &t(hint),
                rect(b.x + 265., b.y, 130., b.h),
                &th.text_dim(10.).middle().center().trim(),
            );
        }
        if last >= 5 {
            fill_shape(
                ui,
                th,
                rect(
                    r.right() - 3.,
                    r.y + 38. + a.first as f32 * 130. / (last + 1) as f32,
                    2.,
                    650. / (last + 1) as f32,
                ),
                1.,
                th.ink.a(0.5),
            );
        }
        let op = if a.path.is_some() && ui.take_key(67, true, true) {
            Op::CopyPath
        } else if a.list.iter().any(|item| item.0 == Op::CopyItem) && ui.take_key(67, true, false) {
            Op::CopyItem
        } else if ui.take_key(13, true, false) && a.path.is_some() {
            Op::Reveal
        } else if run {
            a.list[a.cursor].0
        } else {
            return;
        };
        let ok = match op {
            Op::Open => launch(&a.entry.target),
            Op::Switch | Op::Close => pixo_page_home::act_on_window(path, op == Op::Close),
            Op::Admin => elevate(path),
            Op::OpenWith => Command::new("rundll32.exe")
                .args(["shell32.dll,OpenAs_RunDLL", path])
                .spawn()
                .is_ok(),
            Op::Reveal => reveal(path),
            Op::CopyPath => pixo_ui::win::set_clipboard_text(path),
            Op::CopyItem => pixo_tools::shelf_transfer::copy_to_clipboard(Some(path), None),
            Op::Terminal => Command::new("cmd.exe")
                .arg("/d")
                .current_dir(path)
                .spawn()
                .is_ok(),
            Op::Frequent => {
                let hidden = &mut cx.settings.search_hidden_apps;
                if hidden.contains(&a.entry.target) {
                    hidden.retain(|s| s != &a.entry.target);
                    if self.last_hidden.as_ref() == Some(&a.entry.target) {
                        self.last_hidden = None;
                    }
                } else {
                    hidden.push(a.entry.target.clone());
                    self.last_hidden = Some(a.entry.target.clone());
                }
                if let Some(idx) = &mut self.index {
                    idx.starter_source = None;
                }
                self.actions = None;
                self.focus_next = true;
                cx.cmds.push(Cmd::SettingsChanged);
                ui.animate();
                return;
            }
        };
        if ok {
            if matches!(op, Op::Open | Op::Switch | Op::Admin) {
                if let Some(idx) = &self.index {
                    idx.apps.used(&a.entry);
                    if cx.settings.search_learn {
                        idx.apps.picked(&self.query, &a.entry);
                    }
                    if cx.settings.search_recent {
                        idx.apps.searched(&self.query);
                    }
                }
            }
            self.actions = None;
            cx.cmds.push(Cmd::Close);
        } else {
            a.failed = true;
            ui.animate();
        }
    }
}

pub(super) fn compact(path: &str, n: usize) -> String {
    let len = path.chars().count();
    if len <= n {
        path.into()
    } else {
        format!("…{}", path.chars().skip(len - n + 1).collect::<String>())
    }
}

pub(super) fn parent(path: &str) -> String {
    compact(
        Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or(path),
        43,
    )
}

#[derive(Default)]
pub(super) struct Details {
    labels: std::collections::HashMap<String, String>,
    pending: Option<std::sync::mpsc::Receiver<Vec<(String, String)>>>,
}
impl Details {
    pub(super) fn get(&self, path: &str) -> Option<&String> {
        self.labels.get(path)
    }
    pub(super) fn update<'a>(
        &mut self,
        entries: impl Iterator<Item = &'a Entry>,
        engine: Arc<SearchEngine>,
        wake: Option<Wake>,
    ) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(batch) => self.labels.extend(batch),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => {}
            }
            self.pending = None;
        }
        let paths: Vec<_> = entries
            .filter(|e| {
                matches!(e.kind, Kind::Folder | Kind::File) && !self.labels.contains_key(&e.target)
            })
            .map(|e| (e.target.clone(), e.kind == Kind::Folder))
            .collect();
        if paths.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        let _ = std::thread::Builder::new()
            .name("search-details".into())
            .spawn(move || {
                let data = paths
                    .into_iter()
                    .map(|(path, folder)| {
                        let f = engine.file_facts(&path, folder);
                        let mut label = if f.size >= 0 {
                            pixo_tools::toolbox::size_text(f.size as u64)
                        } else if folder {
                            t("Folder")
                        } else {
                            t("File")
                        };
                        if f.modified > 0 {
                            let date = pixo_core::time::local_from_unix(f.modified);
                            label +=
                                &format!("\n{:04}-{:02}-{:02}", date.year, date.month, date.day);
                        }
                        (path, label)
                    })
                    .collect();
                if tx.send(data).is_ok() {
                    if let Some(wake) = wake {
                        wake();
                    }
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arrows_preserve_selection_and_caret() {
        use pixo_ui::{Gfx, Input, KeyPress, UiState};
        pixo_ui::win::init_com();
        let g = Gfx::new(true).unwrap();
        let off = g.offscreen(440, 268, 1.).unwrap();
        let mut page = SearchPage {
            query: "exc".into(),
            launcher: true,
            focus_next: true,
            ..Default::default()
        };
        let mut settings = Default::default();
        let th = pixo_kit::Theme::for_key("g6", 16);
        let mut menu = Default::default();
        let mut cmds = vec![];
        let mut cx = Cx {
            settings: &mut settings,
            th: &th,
            menu: &mut menu,
            cmds: &mut cmds,
            current: true,
        };
        let mut input = Input::default();
        input.focused = true;
        let mut state = UiState::default();
        for (i, key) in [0, 40, 37, 39, 39, 40, 37, 0, 39, 8, 0, 39, 27]
            .into_iter()
            .enumerate()
        {
            if key != 0 {
                input.keys.push(KeyPress {
                    vk: key,
                    ctrl: false,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
            let mut cv = off.begin(&g);
            cv.fill_rect(rect(0., 0., 440., 268.), &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut state, i as f64);
            if i == 0 {
                ui.edit_state(id("search.query")).to_end(&page.query);
            }
            page.draw(&mut ui, &mut cx, rect(0., 0., 440., 268.));
            off.end(&g, ui.end()).unwrap();
            if let Some(dir) = std::env::var_os("PIXO_ACTION_RENDER") {
                if matches!(i, 1 | 5) {
                    off.save_png(
                        &g,
                        &std::path::PathBuf::from(dir).join(format!("action-review-{i}.png")),
                    )
                    .unwrap();
                }
            }
            assert_eq!(
                page.actions.is_some(),
                matches!(i, 4 | 5 | 8 | 11),
                "frame {i}"
            );
            if i != 0 {
                assert_eq!(page.selected, 1);
            }
            if let Some(a) = &page.actions {
                assert!(a.entry.target.contains("beta"));
            }
            assert_eq!(page.query, "exc");
            input.end_frame();
        }

        cx.settings.search_hidden_apps = vec!["first".into(), "last".into()];
        page.last_hidden = Some("last".into());
        for (i, typed) in ["exc", ""].into_iter().enumerate() {
            page.query = typed.into();
            page.focus_next = true;
            input.keys.push(KeyPress {
                vk: 90,
                ctrl: true,
                shift: false,
                alt: false,
                repeat: false,
            });
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, 20. + i as f64);
            page.draw(&mut ui, &mut cx, rect(0., 0., 440., 268.));
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
            assert_eq!(cx.settings.search_hidden_apps.len(), 2 - i);
        }
        assert_eq!(cx.settings.search_hidden_apps, ["first"]);
        assert!(page.last_hidden.is_none());
    }

    #[test]
    fn path_actions_are_specific_to_target() {
        let ops = |s: &str, k| {
            Actions::new(&Entry::new("test", s, k, None), false)
                .list
                .into_iter()
                .map(|a| a.0)
                .collect::<Vec<_>>()
        };
        use Op::*;
        assert_eq!(
            ops(r"C:\my folder\a.py", Kind::File),
            [Open, OpenWith, Reveal, CopyPath, CopyItem]
        );
        assert_eq!(
            ops(r"C:\my folder", Kind::Folder),
            [Open, Reveal, CopyPath, CopyItem, Terminal]
        );
        assert!(ops(r"C:\main.EXE", Kind::File).contains(&Admin));
        assert_eq!(
            ops(r"shell:AppsFolder\Microsoft.App!Store", Kind::App),
            [Open, Frequent]
        );
        assert!(!executable(r"\\host\share\a.exe"));
        assert_ne!(parent(r"C:\a\exceptions.py"), parent(r"C:\b\exceptions.py"));
    }
}
