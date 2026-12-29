//! Only selected app identities and fractions of each display's usable area go to disk.
//! Window handles and process creation times are useful within this session only.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_WINDOWS: usize = 24;
pub const MAX_DESKS: usize = 20;
pub type Book = [Option<Layout>; MAX_DESKS];
pub type Counts = [Availability; MAX_DESKS];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Availability {
    pub open: usize,
    pub ambiguous: bool,
}

// Keep the original slot numbers (including gaps) for saved shortcuts. An
// older file is expanded in memory and only rewritten on an explicit save.
pub fn read_book(mut entries: Vec<Option<Layout>>) -> Option<Book> {
    if !matches!(entries.len(), 3 | MAX_DESKS) || !entries.iter().flatten().all(Layout::valid) {
        return None;
    }
    entries.resize_with(MAX_DESKS, || None);
    entries.try_into().ok()
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Arrangement {
    #[default]
    Current,
    Grid,
    Main,
}

impl Arrangement {
    pub const ALL: [Self; 3] = [Self::Current, Self::Grid, Self::Main];

    pub fn label(self) -> &'static str {
        match self {
            Self::Current => "As arranged",
            Self::Grid => "Even tiles",
            Self::Main => "Main + stack",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Current => Self::Grid,
            Self::Grid => Self::Main,
            Self::Main => Self::Current,
        }
    }

    // Index is local to one display. Distribute the final row across the
    // remaining width, keeping every selected window in the work area.
    pub fn placement(self, index: usize, count: usize) -> Bounds {
        if count <= 1 {
            return Bounds::FULL;
        }
        let grid = |i: usize, n: usize, cols: usize| {
            let row = i / cols;
            let width = 1. / cols.min(n - row * cols) as f32;
            let height = 1. / n.div_ceil(cols) as f32;
            Bounds {
                x: (i % cols) as f32 * width,
                y: row as f32 * height,
                w: width,
                h: height,
            }
        };
        if self == Self::Main {
            if index == 0 {
                return Bounds {
                    w: 0.6,
                    ..Bounds::FULL
                };
            }
            return grid(index - 1, count - 1, (count - 1).div_ceil(4)).in_area(Bounds {
                x: 0.6,
                w: 0.4,
                ..Bounds::FULL
            });
        }
        grid(index, count, (count as f32).sqrt().ceil() as usize)
    }
}

#[test]
fn templates_cover_one_work_area_without_overlap() {
    for layout in [Arrangement::Grid, Arrangement::Main] {
        for count in 1..=MAX_WINDOWS {
            let mut area = 0.;
            for i in 0..count {
                let b = layout.placement(i, count);
                assert!(b.valid() && b.x >= 0. && b.y >= 0.);
                assert!(b.x + b.w <= 1.00001 && b.y + b.h <= 1.00001);
                area += b.w * b.h;
                for j in 0..i {
                    let a = layout.placement(j, count);
                    assert!(
                        a.x + a.w <= b.x + 0.00001
                            || b.x + b.w <= a.x + 0.00001
                            || a.y + a.h <= b.y + 0.00001
                            || b.y + b.h <= a.y + 0.00001
                    );
                }
            }
            assert!((area - 1.).abs() < 0.00001);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    pub handle: isize,
    pub pid: u32,
    pub created: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Slot {
    pub path: String,
    pub class: String,
    pub screen: usize,
    pub bounds: Bounds,
    pub maximized: bool,
    pub multiple: bool,
    #[serde(skip)]
    pub live: Option<Identity>,
    #[serde(skip)]
    pub minimized: bool,
}

impl Slot {
    pub fn label(&self) -> &str {
        let file = self.path.rsplit('\\').next().unwrap_or("");
        file.rsplit_once('.').map_or(file, |(stem, _)| stem)
    }
    pub fn same_app(&self, other: &Self) -> bool {
        self.class == other.class
            && (self.path.eq_ignore_ascii_case(&other.path)
                || crate::launch::same_install(&self.path, &other.path))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub profile: Profile,
    pub name: String,
    pub slots: Vec<Slot>,
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub background: Option<u32>,
    pub live: bool,
}

impl Layout {
    pub fn screens(&self) -> Vec<usize> {
        self.slots
            .iter()
            .map(|s| s.screen)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
    pub fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= 32
            && (1..=MAX_WINDOWS).contains(&self.slots.len())
            && self.slots.iter().all(|s| {
                s.bounds.valid()
                    && local_exe(&s.path)
                    && !s.class.is_empty()
                    && s.class.len() <= 1024
            })
    }
}

pub fn local_exe(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 7
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe")
        && !path[3..].contains(['/', ':', '"'])
        && !path.chars().any(char::is_control)
        && path[3..]
            .split('\\')
            .all(|s| !s.is_empty() && !s.ends_with([' ', '.']))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Bounds {
    pub const FULL: Self = Self {
        x: 0.,
        y: 0.,
        w: 1.,
        h: 1.,
    };

    pub fn valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w > 0.
            && self.h > 0.
    }

    // Windows includes a few invisible resize pixels at the edges. Preserve small
    // overhangs for snapped windows but never strand a title bar on a lost display.
    pub fn fitted(self) -> Self {
        let w = self.w.clamp(0.04, 1.02);
        let h = self.h.clamp(0.04, 1.02);
        Self {
            x: self.x.clamp(-0.01, (1.01 - w).max(-0.01)),
            y: self.y.clamp(-0.01, (1.01 - h).max(-0.01)),
            w,
            h,
        }
    }
    pub fn in_area(self, area: Self) -> Self {
        Self {
            x: area.x + self.x * area.w,
            y: area.y + self.y * area.h,
            w: self.w * area.w,
            h: self.h * area.h,
        }
    }
}

/// Keep connected screens in place. Fill unused monitors before sharing any
/// work area. All slots on a saved screen use the same tile.
pub fn destination(s: &Slot, used: &[usize], count: usize) -> (usize, Bounds, bool) {
    // Layout::screens is sorted, so missing screens follow connected ones.
    let count = count.max(1);
    let i = used.iter().position(|&j| j == s.screen).unwrap_or(0);
    let display = if s.screen < count {
        s.screen
    } else if i < count {
        let connected = used.partition_point(|&j| j < count);
        (0..count)
            .filter(|j| !used.contains(j))
            .nth(i - connected)
            .unwrap_or(0)
    } else {
        // Every monitor already has a screen. Spread overflow evenly.
        i % count
    };
    let shared = used.len() / count + usize::from(display < used.len() % count);
    if shared <= 1 {
        return (display, s.bounds.fitted(), s.maximized);
    }
    let area = Arrangement::Grid.placement(i / count, shared);
    let b = if s.maximized {
        Bounds::FULL
    } else {
        s.bounds.fitted()
    };
    (display, b.in_area(area), false)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Match {
    Exact(usize),
    Missing,
    Ambiguous,
}

/// Never guess by window title, stacking order, or a reused HWND.
pub fn matching(target: &Slot, candidates: &[Slot]) -> Match {
    let mut first = None;
    let mut multiple = target.multiple;
    for (i, app) in candidates
        .iter()
        .enumerate()
        .filter(|(_, s)| target.same_app(s))
    {
        if target.live.is_some() && target.live == app.live {
            return Match::Exact(i);
        }
        multiple |= first.is_some();
        first = Some(i);
    }
    match first {
        None => Match::Missing,
        Some(_) if multiple => Match::Ambiguous,
        Some(i) => Match::Exact(i),
    }
}

/// Count app instances once, even after restarting with several saved
/// windows belonging to one executable. Counts do not authorize placement.
pub fn count_open(book: &Book, windows: &[Slot]) -> Counts {
    let mut used = vec![false; windows.len()];
    std::array::from_fn(|i| {
        let Some(layout) = &book[i] else {
            return Availability::default();
        };
        used.fill(false);
        let mut result = Availability::default();
        for slot in &layout.slots {
            // Count by app independently of placement. An ambiguous slot may
            // precede an exact live match for the same app in the saved list.
            result.ambiguous = result.ambiguous || matching(slot, windows) == Match::Ambiguous;
            if let Some(j) = windows
                .iter()
                .enumerate()
                .position(|(j, w)| !used[j] && slot.same_app(w))
            {
                used[j] = true;
                result.open += 1;
            }
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dummy(i: usize) -> Slot {
        Slot {
            path: r"C:\App\Editor.exe".into(),
            class: "editor".into(),
            screen: i,
            maximized: true,
            multiple: false,
            bounds: Bounds::FULL,
            live: Some(Identity {
                handle: i as isize,
                pid: 100,
                created: 10,
            }),
            minimized: false,
        }
    }

    #[test]
    fn vanished_monitor_partitions_each_saved_screen() {
        let (d, left, max) = destination(&dummy(0), &[0, 1], 1);
        let (_, right, _) = destination(&dummy(1), &[0, 1], 1);
        assert_eq!(
            (d, left.w, left.x, right.w, right.x, max),
            (0, 0.5, 0., 0.5, 0.5, false)
        );
        assert_eq!(destination(&dummy(3), &[3], 1), (0, Bounds::FULL, true));
        assert_eq!(destination(&dummy(1), &[0, 1], 2), (1, Bounds::FULL, true));
    }
    #[test]
    fn disconnected_display_takes_free_monitor_without_moving_existing_desk() {
        let used = [1, 3];
        assert_eq!(destination(&dummy(1), &used, 2), (1, Bounds::FULL, true));
        assert_eq!(destination(&dummy(3), &used, 2), (0, Bounds::FULL, true));
    }
    #[test]
    fn overflow_tiles_only_displays_that_share_a_monitor() {
        let used = [0, 1, 2];
        let (display, left, max) = destination(&dummy(0), &used, 2);
        let (other, right, _) = destination(&dummy(2), &used, 2);
        assert_eq!(
            (display, other, left.w, right.x, max),
            (0, 0, 0.5, 0.5, false)
        );
        assert_eq!(destination(&dummy(1), &used, 2), (1, Bounds::FULL, true));

        // Two windows from the third desk keep their proportions within its tile.
        let mut split = dummy(2);
        split.maximized = false;
        split.bounds.w = 0.5;
        let (_, a, _) = destination(&split, &used, 2);
        split.bounds.x = 0.5;
        let (_, b, _) = destination(&split, &used, 2);
        assert_eq!((a.x, a.w, b.x, b.w), (0.5, 0.25, 0.75, 0.25));
    }
    #[test]
    fn disk_layout_never_recovers_a_live_launch_identity() {
        let file = std::env::temp_dir().join(format!(
            "pixo-desks-roundtrip-{}-{}.json",
            std::process::id(),
            pixo_core::time::tick_ms()
        ));
        let l = Layout {
            profile: Default::default(),
            name: "Work".into(),
            slots: vec![dummy(0)],
        };
        assert!(pixo_core::store::save_path(&file, &[Some(l), None, None]));
        let mut book = read_book(pixo_core::store::load_path(&file).unwrap()).unwrap();
        book[19] = book[0].clone();
        assert!(pixo_core::store::save_path(&file, &book));
        let reloaded = read_book(pixo_core::store::load_path(&file).unwrap()).unwrap();
        let saved = reloaded[19].as_ref().unwrap();
        pixo_core::store::delete_backup(&file);
        std::fs::remove_file(file).unwrap();
        assert!(saved.valid());
        assert_eq!(saved.slots[0].live, None);
    }
    #[test]
    fn one_window_cannot_fill_two_saved_positions() {
        let mut book = Book::default();
        book[0] = Some(Layout {
            profile: Default::default(),
            name: "Work".into(),
            slots: vec![dummy(1), dummy(2)],
        });
        book[19] = book[0].clone();
        assert_eq!(count_open(&book, &[dummy(3)])[0].open, 1);
        let counts = count_open(&book, &[dummy(3), dummy(4)]);
        assert_eq!(counts[0].open, 2);
        assert!(counts[0].ambiguous);
        assert_eq!(counts[19], counts[0]);
        assert!(!count_open(&book, &[dummy(1), dummy(2)])[19].ambiguous);
        let mixed = count_open(&book, &[dummy(2), dummy(3)])[19];
        assert_eq!(mixed.open, 2);
        assert!(mixed.ambiguous);
    }
    #[test]
    fn upgrade_keeps_shortcut_slots_and_rejects_wrong_lengths() {
        let work = Some(Layout {
            profile: Default::default(),
            name: "Work".into(),
            slots: vec![dummy(0)],
        });
        let mut book = read_book(vec![None, None, work.clone()]).unwrap();
        assert!(book[0].is_none());
        assert_eq!(book[2].as_ref().unwrap().name, "Work");
        book[19] = work;
        assert!(read_book(Vec::from(book)).unwrap()[19].is_some());
        for n in [0, 2, 4, 19, 21] {
            assert!(read_book(vec![None; n]).is_none());
        }
    }
    #[test]
    fn duplicate_windows_must_not_swap_on_z_order_change() {
        assert_eq!(matching(&dummy(1), &[dummy(0), dummy(1)]), Match::Exact(1));
        let mut persisted = dummy(0);
        persisted.live = None;
        assert_eq!(
            matching(&persisted, &[dummy(2), dummy(1)]),
            Match::Ambiguous
        );
        persisted.multiple = true;
        assert_eq!(matching(&persisted, &[dummy(2)]), Match::Ambiguous);
        assert_eq!(matching(&persisted, &[]), Match::Missing);
    }
    #[test]
    fn no_shell_commands_unc_or_relative_paths() {
        assert!(local_exe(r"C:\Program Files\sample.EXE"));
        for p in [
            r"\\server\share\x.exe",
            r"C:\..\x.exe",
            r"app.exe",
            r"C:\app.exe -s",
            r"C:\a.exe:evil.exe",
            r"C:/tools/x.exe",
            "🦀.exe",
        ] {
            assert!(!local_exe(p), "{p}");
        }
    }
}
