//! Discord desktop's exposed call controls. Never infer a speaker from app volume.
//! The active voice session and the text channel in view can be different.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Destination {
    window: calls::Win,
    route: String,
    editor: String,
    side: Option<String>,
    pub name: String,
    pub server: bool,
}

#[derive(Default)]
pub struct Room {
    pub targets: Vec<Destination>,
    pub multiple_editors: bool,
    pub people: Vec<Person>,
    pub lines: Vec<String>,
    pub media: Vec<Option<Thumbnail>>,
}

pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub struct Person {
    pub name: String,
    pub speaking: bool,
    pub muted: bool,
    pub streaming: bool,
}

fn channel(url: &str) -> Option<(&str, &str)> {
    // The desktop client can append a message anchor or query to a channel.
    let url = url.split(['?', '#']).next()?.trim_end_matches('/');
    let rest = ["discord.com", "ptb.discord.com", "canary.discord.com"]
        .into_iter()
        .find_map(|domain| url.strip_prefix(&format!("https://{domain}/channels/")))?;
    let mut ids = rest.split('/');
    let server = ids.next()?;
    let chat = ids.next()?;
    if let Some(post) = ids.next() {
        if !crate::discord::valid_id(post) || ids.next().is_some() {
            return None;
        }
    }
    ((server == "@me" || crate::discord::valid_id(server)) && crate::discord::valid_id(chat))
        .then_some((server, chat))
}

fn kind(a: &IUIAutomation, id: UIA_CONTROLTYPE_ID) -> Option<IUIAutomationCondition> {
    unsafe {
        a.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(id.0))
            .ok()
    }
}
pub(super) fn route(a: &IUIAutomation, root: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let doc = root
            .FindFirst(TreeScope_Descendants, &kind(a, UIA_DocumentControlTypeId)?)
            .ok()?;
        let value = doc
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()?
            .CurrentValue()
            .ok()?
            .to_string();
        let (server, chat) = channel(&value)?;
        Some(format!("{server}/{chat}"))
    }
}

fn class(s: &str, prefix: &str) -> bool {
    s.split_whitespace()
        .any(|part| part.split('_').next() == Some(prefix))
}

// In the grid Discord uses "Call tile, stream, Name" for a second
// presentation of the same person. Plain participant labels are already names.
fn tile_label(label: &str, grid: bool) -> (&str, bool) {
    let label = label.trim();
    if grid {
        if let Some((_, tail)) = label.split_once(", ") {
            if let Some((kind, name)) = tail.split_once(", ") {
                if matches!(
                    kind.to_ascii_lowercase().as_str(),
                    "stream" | "diffusion" | "transmisión" | "partage d’écran" | "screen share"
                ) {
                    return (name.trim(), true);
                }
            }
            return (tail.trim(), false);
        }
    }
    (label, false)
}

fn merge_streams(people: &mut Vec<Person>, streams: Vec<Person>) {
    for stream in streams {
        if let Some(owner) = people.iter_mut().find(|p| p.name == stream.name) {
            owner.streaming = true;
        } else {
            people.push(stream);
        }
    }
}

#[test]
fn grid_stream_has_one_owner_and_no_extra_member() {
    let (name, streaming) = tile_label("Call tile, stream, Alex", true);
    assert_eq!(name, "Alex");
    assert!(streaming);
    assert_eq!(tile_label("Call tile, Alex", true), ("Alex", false));
    assert_eq!(tile_label("Alex, Jr.", false), ("Alex, Jr.", false));
    let mut people = vec![Person {
        name: name.into(),
        muted: false,
        speaking: true,
        streaming: false,
    }];
    merge_streams(
        &mut people,
        vec![Person {
            name: name.into(),
            muted: false,
            speaking: false,
            streaming,
        }],
    );
    assert_eq!(people.len(), 1);
    assert!(people[0].streaming && people[0].speaking);
}

// Chromium sometimes draws the active-speaker outline on an inaccessible
// overlay. Only check the rim of a visible, identified Discord participant.
// Four tiny strips, never a frame. Ignore solid green tile backgrounds.
fn voice_green(rgb: u32) -> bool {
    let r = (rgb & 255) as i32;
    let g = ((rgb >> 8) & 255) as i32;
    let b = ((rgb >> 16) & 255) as i32;
    g >= 120 && g - r > 62 && g - b > 33 && (15..=80).contains(&(b - r))
}

#[test]
fn speech_and_message_metadata_are_distinct() {
    assert!(voice_green(0x609e3d));
    assert!(!voice_green(0xffffff));
    assert!(!voice_green(0x0000ff));
    assert!(clock_label("9:41 PM"));
    assert!(clock_label("21:41"));
    assert!(!clock_label("Monday, December 27, 2026 9:41 PM"));
    assert_eq!(clean("hey\t😁\n👩‍💻"), "hey 😁 👩‍💻");
}

fn voice_border(hwnd: HWND, row: &IUIAutomationElement) -> bool {
    use windows::Win32::{Foundation::POINT, Graphics::Gdi::*};
    unsafe {
        let Ok(b) = row.CurrentBoundingRectangle() else {
            return false;
        };
        if b.right - b.left < 60 || b.bottom - b.top < 45 {
            return false;
        }
        let x = (b.left + b.right) / 2;
        let y = (b.top + b.bottom) / 2;
        let points = [
            (x, b.top),
            (x, b.bottom - 10),
            (b.left, y),
            (b.right - 10, y),
        ];
        let dc = GetDC(None);
        if dc.0.is_null() {
            return false;
        }
        let mem = CreateCompatibleDC(Some(dc));
        let bmp = CreateCompatibleBitmap(dc, 10, 10);
        let mut hits = 0;
        if !mem.0.is_null() && !bmp.0.is_null() {
            let old = SelectObject(mem, bmp.into());
            for (i, (x, y)) in points.into_iter().enumerate() {
                let vertical = i < 2;
                let pt = POINT {
                    x: x + if vertical { 0 } else { 5 },
                    y: y + if vertical { 5 } else { 0 },
                };
                if GetAncestor(WindowFromPoint(pt), GA_ROOT) != hwnd {
                    continue;
                }
                let (w, h) = if vertical { (1, 10) } else { (10, 1) };
                if BitBlt(mem, 0, 0, w, h, Some(dc), x, y, SRCCOPY).is_err() {
                    continue;
                }
                let sample = |n| {
                    let d = if i % 2 == 0 { n } else { 9 - n };
                    voice_green(
                        if vertical {
                            GetPixel(mem, 0, d)
                        } else {
                            GetPixel(mem, d, 0)
                        }
                        .0,
                    )
                };
                if !sample(9) && (0..5).any(sample) {
                    hits += 1;
                    if hits >= 2 {
                        break;
                    }
                }
            }
            SelectObject(mem, old);
        }
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, dc);
        hits >= 2
    }
}

fn person(a: &IUIAutomation, row: &IUIAutomationElement, root_class: &str) -> Option<Person> {
    unsafe {
        let items = row
            .FindAllBuildCache(TreeScope_Descendants, &a.CreateTrueCondition().ok()?, &{
                let cache = a.CreateCacheRequest().ok()?;
                cache.AddProperty(UIA_ClassNamePropertyId).ok()?;
                cache.AddProperty(UIA_NamePropertyId).ok()?;
                cache
            })
            .ok()?;
        parse_member(
            root_class,
            (0..items.Length().ok()?.min(42)).filter_map(|i| items.GetElement(i).ok()),
        )
    }
}

fn parse_member(
    root_class: &str,
    items: impl Iterator<Item = IUIAutomationElement>,
) -> Option<Person> {
    unsafe {
        let mut name = None;
        let mut streaming = false;
        let mut speaking = class(root_class, "speaking");
        let mut muted = class(root_class, "muted") || class(root_class, "micMuted");
        for item in items {
            let css = item.CachedClassName().ok()?.to_string();
            speaking |= class(&css, "speaking")
                || class(&css, "avatarSpeaking")
                || class(&css, "isSpeaking");
            muted |= class(&css, "muted") || class(&css, "micMuted");
            if class(&css, "focusTarget")
                || class(&css, "username")
                || class(&css, "name")
                || class(&css, "displayName")
            {
                let label = item.CachedName().ok()?.to_string();
                if !label.trim().is_empty() && name.is_none() {
                    let (who, share) = tile_label(
                        &label,
                        class(root_class, "tileChild") && class(&css, "focusTarget"),
                    );
                    if !who.is_empty() {
                        name = Some(who.to_owned());
                        streaming = share;
                    }
                }
            }
        }
        Some(Person {
            name: name?,
            streaming,
            speaking: speaking && !muted,
            muted,
        })
    }
}

const MAX_MEMBERS: usize = 256;

// Walk cached descendants in document order. A single UIA round trip for the
// selected channel keeps the worker responsive in crowded server rooms.
fn descendants(
    root: &IUIAutomationElement,
    limit: usize,
) -> impl Iterator<Item = IUIAutomationElement> {
    let mut pending = vec![root.clone()];
    std::iter::from_fn(move || unsafe {
        let node = pending.pop()?;
        if let Ok(children) = node.GetCachedChildren() {
            let n = (children.Length().unwrap_or_default().max(0) as usize)
                .min(limit.saturating_sub(pending.len()));
            pending.extend(
                (0..n as i32)
                    .rev()
                    .filter_map(|i| children.GetElement(i).ok()),
            );
        }
        Some(node)
    })
    .take(limit)
}

// Only inspect the selected voice channel. An adjacent channel may contain
// other people with the same display name.
fn server_roster(
    a: &IUIAutomation,
    root: &IUIAutomationElement,
    chat: &str,
) -> Option<Vec<Person>> {
    unsafe {
        let key = format!("channels___{chat}");
        let cond = a
            .CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(key.as_str()))
            .ok()?;
        let node = root.FindFirst(TreeScope_Descendants, &cond).ok()?;
        let cache = a.CreateCacheRequest().ok()?;
        cache.AddProperty(UIA_ClassNamePropertyId).ok()?;
        cache.AddProperty(UIA_NamePropertyId).ok()?;
        cache.SetTreeScope(TreeScope_Subtree).ok()?;
        let channel = node.BuildUpdatedCache(&cache).ok()?;
        let mut members = Vec::new();
        for row in descendants(&channel, MAX_MEMBERS * 48) {
            let Ok(css) = row.CachedClassName() else {
                continue;
            };
            let css = css.to_string();
            if class(&css, "voiceState") {
                if let Some(p) = parse_member(&css, descendants(&row, 43).skip(1)) {
                    members.push(p);
                    if members.len() == MAX_MEMBERS {
                        break;
                    }
                }
            }
        }
        Some(members)
    }
}

fn row_channel(id: &str) -> Option<&str> {
    let (chat, post) = id.strip_prefix("chat-messages-")?.split_once('-')?;
    (crate::discord::valid_id(chat) && crate::discord::valid_id(post)).then_some(chat)
}

// A voice chat can be open in a pane next to the main text channel.
// Never associate a side composer with rows outside its own chat container.
fn scoped_chat(a: &IUIAutomation, edit: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let walker = a.ControlViewWalker().ok()?;
        let mut parent = walker.GetParentElement(edit).ok()?;
        for _ in 0..5 {
            if class(&parent.CurrentClassName().ok()?.to_string(), "chatContent") {
                let cache = a.CreateCacheRequest().ok()?;
                cache.AddProperty(UIA_AutomationIdPropertyId).ok()?;
                let rows = parent
                    .FindAllBuildCache(
                        TreeScope_Descendants,
                        &kind(a, UIA_ListItemControlTypeId)?,
                        &cache,
                    )
                    .ok()?;
                let mut id: Option<String> = None;
                let n = rows.Length().ok()?;
                if n > 160 {
                    return None;
                }
                for i in 0..n {
                    let value = rows
                        .GetElement(i)
                        .ok()?
                        .CachedAutomationId()
                        .ok()?
                        .to_string();
                    if let Some(chat) = row_channel(&value) {
                        if id.as_deref().is_some_and(|prev| prev != chat) {
                            return None;
                        }
                        if id.is_none() {
                            id = Some(chat.to_owned())
                        }
                    }
                }
                return id;
            }
            parent = walker.GetParentElement(&parent).ok()?;
        }
        None
    }
}

// Only mirror an on-screen Discord attachment. Never fetch arbitrary URLs,
// read the clipboard or persist frames. Reject occluded and clipped areas.
fn thumbnail(hwnd: HWND, item: &IUIAutomationElement) -> Option<Thumbnail> {
    use windows::Win32::{
        Foundation::{POINT, RECT},
        Graphics::Gdi::*,
    };
    unsafe {
        let b = item.CurrentBoundingRectangle().ok()?;
        let (w, h) = (b.right - b.left, b.bottom - b.top);
        if !(12..=2048).contains(&w) || !(12..=2048).contains(&h) || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut p = POINT {
            x: b.left,
            y: b.top,
        };
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client).ok()?;
        if !ScreenToClient(hwnd, &mut p).as_bool()
            || p.x < 0
            || p.y < 0
            || p.x + w > client.right
            || p.y + h > client.bottom
        {
            return None;
        }
        let mut above = hwnd;
        while let Ok(next) = GetWindow(above, GW_HWNDPREV) {
            if next == hwnd || next == above {
                return None;
            }
            above = next;
            let mut other = RECT::default();
            if IsWindowVisible(next).as_bool()
                && GetWindowRect(next, &mut other).is_ok()
                && other.left < b.right
                && other.right > b.left
                && other.top < b.bottom
                && other.bottom > b.top
            {
                return None;
            }
        }
        let scale = (128. / w.max(h) as f32).min(1.);
        let width = ((w as f32 * scale) as i32).max(1);
        let height = ((h as f32 * scale) as i32).max(1);
        // Chromium may give a black client DC for GPU-composited images.
        // Restrict sampling to the verified, uncovered attachment rectangle.
        let visible = || {
            [
                (b.left, b.top),
                (b.right - 1, b.top),
                (b.left, b.bottom - 1),
                (b.right - 1, b.bottom - 1),
                (b.left + w / 2, b.top + h / 2),
            ]
            .into_iter()
            .all(|(x, y)| GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) == hwnd)
        };
        if !visible() {
            return None;
        }
        let src = GetDC(None);
        if src.0.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(src));
        let bmp = CreateCompatibleBitmap(src, width, height);
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        let mut rows = 0;
        if !mem.0.is_null() && !bmp.0.is_null() {
            let old = SelectObject(mem, bmp.into());
            SetStretchBltMode(mem, HALFTONE);
            let ok = StretchBlt(
                mem,
                0,
                0,
                width,
                height,
                Some(src),
                b.left,
                b.top,
                w,
                h,
                SRCCOPY,
            )
            .as_bool();
            SelectObject(mem, old);
            if ok {
                let mut info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                rows = GetDIBits(
                    mem,
                    bmp,
                    0,
                    height as u32,
                    Some(bgra.as_mut_ptr().cast()),
                    &mut info,
                    DIB_RGB_COLORS,
                );
            }
        }
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, src);
        if rows != height
            || !visible()
            || bgra.chunks_exact(4).all(|p| p[..3] == [0, 0, 0])
            || item.CurrentBoundingRectangle().ok()? != b
            || item.CurrentIsOffscreen().ok()?.as_bool()
        {
            return None;
        }
        for pixel in bgra.chunks_exact_mut(4) {
            pixel[3] = 255
        }
        Some(Thumbnail {
            width: width as u32,
            height: height as u32,
            bgra,
        })
    }
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn clock_label(s: &str) -> bool {
    let Some((hour, rest)) = s.split_once(':') else {
        return false;
    };
    !hour.is_empty()
        && hour.len() <= 2
        && hour.bytes().all(|x| x.is_ascii_digit())
        && rest.starts_with(|c: char| c.is_ascii_digit())
        && rest.len() <= 10
}

// Read leaf content instead of the list item's flattened accessible name,
// which includes buttons, full dates, reactions and quoted messages.
fn message(
    a: &IUIAutomation,
    row: &IUIAutomationElement,
    hwnd: HWND,
    allow_media: bool,
) -> Option<(String, Option<Thumbnail>)> {
    unsafe {
        let cache = a.CreateCacheRequest().ok()?;
        for prop in [
            UIA_ClassNamePropertyId,
            UIA_NamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ControlTypePropertyId,
            UIA_IsOffscreenPropertyId,
        ] {
            cache.AddProperty(prop).ok()?;
        }
        let nodes = row
            .FindAllBuildCache(
                TreeScope_Descendants,
                &a.CreateTrueCondition().ok()?,
                &cache,
            )
            .ok()?;
        let (mut author, mut header, mut time, mut body) =
            (String::new(), String::new(), String::new(), String::new());
        let mut kind = "";
        let mut started = false;
        let mut grouped = false;
        let mut media = None;
        for i in 0..nodes.Length().ok()?.min(128) {
            let node = nodes.GetElement(i).ok()?;
            let css = node.CachedClassName().ok()?.to_string();
            let id = node.CachedAutomationId().ok()?.to_string();
            let ty = node.CachedControlType().ok()?;
            if [
                "buttons",
                "reactions",
                "reactionInner",
                "hoverBarButton",
                "hoverButton",
                "messageAccessoriesButtons",
            ]
            .iter()
            .any(|c| class(&css, c))
            {
                break;
            }
            let label = clean(&node.CachedName().ok()?.to_string());
            if class(&css, "header") {
                header = label;
                continue;
            }
            if class(&css, "username") && !header.is_empty() && !started {
                author = label;
                continue;
            }
            if id.starts_with("message-timestamp-") {
                started = true;
                grouped = header.is_empty();
                let stamp = header.strip_prefix(&author).unwrap_or("").trim();
                if clock_label(stamp) {
                    time = stamp.to_owned()
                }
                continue;
            }
            if id.starts_with("message-content-") {
                started = true
            }
            if !started {
                continue;
            }
            if class(&css, "attachment") || class(&css, "fileName") || class(&css, "filename") {
                kind = "file"
            }
            if class(&css, "inlineMediaEmbed") || class(&css, "imageWrapper") {
                kind = "image"
            }
            if ty == UIA_ImageControlTypeId {
                let emoji = class(&css, "emoji");
                if !emoji || label.is_ascii() {
                    if kind != "file" {
                        kind = if label.to_ascii_lowercase().contains("gif") {
                            "gif"
                        } else {
                            "image"
                        }
                    }
                    if allow_media && media.is_none() && !node.CachedIsOffscreen().ok()?.as_bool() {
                        media = thumbnail(hwnd, &node)
                    }
                }
                if !emoji {
                    continue;
                }
            } else if ty != UIA_TextControlTypeId && ty != UIA_HyperlinkControlTypeId {
                continue;
            }
            if label.is_empty() {
                continue;
            }
            if grouped && time.is_empty() && clock_label(&label) {
                time = label;
                continue;
            }
            if grouped
                && !time.is_empty()
                && body.is_empty()
                && label.len() > time.len()
                && label.ends_with(&time)
            {
                grouped = false;
                continue;
            }
            if !body.is_empty() {
                body.push(' ')
            }
            body.push_str(&label);
            if body.len() > 16_384 {
                break;
            }
        }
        if body.is_empty() {
            body = match kind {
                "file" => "Attachment",
                "image" => "Media",
                "gif" => "GIF",
                _ => return None,
            }
            .into()
        }
        let body = body.chars().take(4096).collect::<String>();
        let mut line = format!("{author}\t{time}\t{body}");
        if !kind.is_empty() {
            line.push('\t');
            line.push_str(kind)
        }
        Some((line, media))
    }
}

// This path is only used by Flow's explicit preview button. Recheck the
// active channel after reading, as Discord can switch rooms during a UIA call.
pub(crate) fn visible_dm(hwnd: isize, pid: u32, expected: &str) -> Option<String> {
    if !crate::discord::valid_id(expected) {
        return None;
    }
    calls::uia::with(|a| unsafe {
        let hwnd = HWND(hwnd as _);
        let root = a.ElementFromHandle(hwnd).ok()?;
        let path = format!("@me/{expected}");
        if root.CurrentProcessId().ok()? as u32 != pid || route(a, &root)? != path {
            return None;
        }
        let cache = a.CreateCacheRequest().ok()?;
        for property in [UIA_AutomationIdPropertyId, UIA_IsOffscreenPropertyId] {
            cache.AddProperty(property).ok()?;
        }
        let condition = a
            .CreateOrCondition(
                &kind(a, UIA_ListItemControlTypeId)?,
                &kind(a, UIA_GroupControlTypeId)?,
            )
            .ok()?;
        let rows = root
            .FindAllBuildCache(TreeScope_Descendants, &condition, &cache)
            .ok()?;
        for i in (0..rows.Length().ok()?).rev().take(512) {
            let row = rows.GetElement(i).ok()?;
            if row.CachedIsOffscreen().ok()?.as_bool() {
                continue;
            }
            let id = row.CachedAutomationId().ok()?.to_string();
            if row_channel(&id) != Some(expected) {
                continue;
            }
            let (line, _) = message(a, &row, hwnd, false)?;
            if row.CurrentAutomationId().ok()?.to_string() != id || route(a, &root)? != path {
                return None;
            }
            return dm_text(&line);
        }
        None
    })
}

fn dm_text(line: &str) -> Option<String> {
    let mut parts = line.splitn(4, '\t');
    let author = parts.next()?.trim();
    let _time = parts.next()?;
    let body = parts.next()?.trim();
    if body.is_empty() || crate::text::find_code(body).is_some() {
        return None;
    }
    Some(if author.is_empty() {
        body.to_owned()
    } else {
        format!("{author} · {body}")
    })
}

#[test]
fn flow_preview_omits_discord_controls_and_preserves_unicode() {
    assert_eq!(
        dm_text("Sam\t11:20\tHi 👋\timage").as_deref(),
        Some("Sam · Hi 👋")
    );
    assert_eq!(dm_text("\t11:20\tGIF\tgif").as_deref(), Some("GIF"));
    assert!(dm_text("Sam\t11:20\t ").is_none());
    assert!(dm_text("unrelated row").is_none());
    assert!(dm_text("Sam\t9:21\tYour verification code is 123456").is_none());
}

fn read(a: &IUIAutomation, w: calls::Win, preview: Option<&Destination>) -> Option<Room> {
    unsafe {
        let root = a.ElementFromHandle(HWND(w.hwnd as _)).ok()?;
        if root.CurrentProcessId().ok()? as u32 != w.pid {
            return None;
        }
        let minimized = IsIconic(HWND(w.hwnd as _)).as_bool();
        let path = route(a, &root)?;
        let (server, chat) = path.split_once('/')?;
        let mut room = Room::default();
        // Only read the visible message rows belonging to this channel. Do not
        // retain the full chat history, or read from notification databases.
        let edits = root
            .FindAll(TreeScope_Descendants, &kind(a, UIA_EditControlTypeId)?)
            .ok()?;
        let labels = labels_for("discord", &w.title);
        let title = strip_unread(&w.title)
            .trim_end_matches(" - Discord")
            .trim_end_matches(" | Discord")
            .trim_start_matches("Discord | ");
        let mut composers = 0;
        for i in 0..edits.Length().ok()? {
            let edit = edits.GetElement(i).ok()?;
            if (!minimized && edit.CurrentIsOffscreen().ok()?.as_bool())
                || edit.CurrentIsPassword().ok()?.as_bool()
                || !edit.CurrentIsEnabled().ok()?.as_bool()
            {
                continue;
            }
            let editor = edit.CurrentName().ok()?.to_string();
            let lower = editor.trim().to_lowercase();
            let slate = class(&edit.CurrentClassName().ok()?.to_string(), "slateTextArea");
            if slate {
                composers += 1;
            }
            let (side, name) = if labels.contains(&lower) {
                (None, title.to_owned())
            } else if slate {
                let Some(room_name) = DIRECT_PREFIXES
                    .iter()
                    .find_map(|prefix| lower.strip_prefix(prefix))
                    .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
                else {
                    continue;
                };
                // Group names and nicknames can differ from the window title.
                // Accept them only when the editor's own message list proves
                // the channel ID. Recheck the same container before submission.
                let Some(id) = scoped_chat(a, &edit) else {
                    continue;
                };
                if id == chat {
                    (Some(id), editor.clone())
                } else if server != "@me" && room_name.starts_with('#') {
                    (Some(id), format!("{room_name} · side chat"))
                } else {
                    continue;
                }
            } else {
                continue;
            };
            if room
                .targets
                .iter()
                .any(|d| d.editor == editor || d.side == side)
            {
                return None;
            }
            room.targets.push(Destination {
                window: w.clone(),
                name,
                server: server != "@me",
                editor,
                route: path.clone(),
                side,
            });
        }
        room.multiple_editors = composers > 1 || room.targets.len() > 1;
        let lines_for = room
            .targets
            .iter()
            .find(|dest| preview.is_some_and(|p| p.same(dest)))
            .map(|dest| dest.side.as_deref().unwrap_or(chat));
        let cache = a.CreateCacheRequest().ok()?;
        for prop in [
            UIA_ClassNamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_IsOffscreenPropertyId,
        ] {
            cache.AddProperty(prop).ok()?;
        }
        let items = a
            .CreateOrCondition(
                &kind(a, UIA_ListItemControlTypeId)?,
                &kind(a, UIA_GroupControlTypeId)?,
            )
            .ok()?;
        let items = a
            .CreateOrCondition(&items, &kind(a, UIA_ButtonControlTypeId)?)
            .ok()?;
        let rows = root
            .FindAllBuildCache(TreeScope_Descendants, &items, &cache)
            .ok()?;
        let mut messages = Vec::new();
        let mut streams = Vec::new();
        for i in 0..rows.Length().ok()? {
            let row = rows.GetElement(i).ok()?;
            let offscreen = row.CachedIsOffscreen().ok()?.as_bool();

            let id = row.CachedAutomationId().ok()?.to_string();
            if !offscreen && lines_for.is_some() && row_channel(&id) == lines_for {
                messages.push(row);
                continue;
            }
            let css = row.CachedClassName().ok()?.to_string();
            if (class(&css, "participant") || class(&css, "tile") || class(&css, "tileChild"))
                && room.people.len() + streams.len() < MAX_MEMBERS
            {
                if let Some(mut p) = person(a, &row, &css) {
                    if !minimized
                        && !offscreen
                        && !p.muted
                        && !p.streaming
                        && !p.speaking
                        && (class(&css, "tileChild")
                            || class(&css, "participant")
                            || class(&css, "tile"))
                    {
                        p.speaking = voice_border(HWND(w.hwnd as _), &row);
                    }
                    if p.streaming {
                        streams.push(p)
                    } else {
                        room.people.push(p)
                    }
                }
            }
        }
        merge_streams(&mut room.people, streams);
        for row in messages.into_iter().rev().take(12) {
            // Discord virtualizes the list and can remove rows during a scan.
            // One disappearing message must not disconnect the whole room.
            if let Some((line, media)) = message(a, &row, HWND(w.hwnd as _), !minimized) {
                room.lines.push(line);
                room.media.push(media);
            }
        }
        if room.people.is_empty() && server != "@me" {
            if let Some(roster) = server_roster(a, &root, chat) {
                room.people = roster;
            }
        }
        if route(a, &root)? != path {
            return None;
        }
        Some(room)
    }
}

pub fn open() -> &'static str {
    match discord_client(&|| true) {
        Ok(window) => Conversation {
            window,
            labels: vec![],
        }
        .open(),
        Err(message) => message,
    }
}

pub fn snapshot(preview: Option<&Destination>) -> Option<Room> {
    // Repeated Sync or page reopening must not pile up blocked COM walks.
    static SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = match SCAN.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::WouldBlock) => return None,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
    };
    let mut wins = discord_clients();
    wins.sort_by_key(|w| std::cmp::Reverse(w.area));
    calls::uia::with(|a| {
        let mut picked = None;
        for w in wins.into_iter().take(4) {
            if let Some(room) = read(a, w, preview) {
                if picked.is_some() {
                    return None;
                }
                picked = Some(room);
            }
        }
        picked
    })
}

impl Destination {
    pub fn same(&self, other: &Self) -> bool {
        self.window.hwnd == other.window.hwnd
            && self.window.pid == other.window.pid
            && self.route == other.route
            && self.side == other.side
            && self.editor == other.editor
            && self.name == other.name
    }
    pub(super) fn matches(
        &self,
        a: &IUIAutomation,
        root: &IUIAutomationElement,
        edit: &IUIAutomationElement,
    ) -> bool {
        route(a, root).as_ref() == Some(&self.route)
            && self
                .side
                .as_ref()
                .is_none_or(|id| scoped_chat(a, edit).as_ref() == Some(id))
    }
    /// Request activation on the thread that received the user's click,
    /// while it still owns the foreground. Never steal focus from another app.
    /// All editor and channel checks still run on the worker before input.
    pub fn request_foreground(&self) {
        unsafe {
            let h = HWND(self.window.hwnd as _);
            let mut pid = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
            if pid != std::process::id() || discord_keys_down() {
                return;
            }
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != self.window.pid {
                return;
            }
            let mut title = [0u16; 512];
            let n = GetWindowTextW(h, &mut title);
            if strip_unread(&String::from_utf16_lossy(&title[..n as usize]))
                == strip_unread(&self.window.title)
            {
                let _ = SetForegroundWindow(h);
            }
        }
    }
    pub fn submit(&self, body: &str, active: &dyn Fn() -> bool) -> &'static str {
        if !active() {
            return "Call changed · draft kept";
        }
        verified_editor_at(
            &self.window,
            body,
            &|name| name == self.editor,
            &|title| strip_unread(title) == strip_unread(&self.window.title) && active(),
            Some(self),
        )
    }
}

#[test]
fn changes_to_channel_or_client_invalidate_a_pinned_chat() {
    let target = Destination {
        window: calls::Win {
            hwnd: 42,
            pid: 1,
            path: "Discord.exe".into(),
            title: "Studio - Discord".into(),
            area: 0,
        },
        name: "Studio".into(),
        route: "@me/1234567890123456".into(),
        side: None,
        editor: "Message Studio".into(),
        server: false,
    };
    let mut other = target.clone();
    other.window.title = "(1) Studio - Discord".into();
    assert!(target.same(&other));
    other.route = "@me/1234567890123457".into();
    assert!(!target.same(&other));
    other = target.clone();
    other.window.pid += 1;
    assert!(!target.same(&other));
    other = target.clone();
    other.side = Some("1234567890123458".into());
    assert!(!target.same(&other));
}

#[test]
fn routes_reject_unrelated_hosts_and_normalize_message_links() {
    assert_eq!(
        channel("https://discord.com/channels/@me/1234567890123456/9876543210987654"),
        Some(("@me", "1234567890123456"))
    );
    assert!(channel("https://discord.com/channels/1234567890123456/1234567890123457").is_some());
    assert!(channel("https://other.test/channels/@me/1234567890123456").is_none());
    assert!(channel("https://discord.com/channels/@me").is_none());
    assert_eq!(
        channel("https://discord.com/channels/@me/1234567890123456/?jump=true#post"),
        Some(("@me", "1234567890123456"))
    );
    assert!(channel("https://discord.com/channels/@me/1234567890123456/bad?jump=true").is_none());
    assert_eq!(
        row_channel("chat-messages-1234567890123456-1234567890123457"),
        Some("1234567890123456")
    );
    assert!(row_channel("chat-messages-1234567890123456-invalid").is_none());
    assert!(!class("notSpeaking_x", "speaking"));
    assert!(class("avatar_x speaking_hash", "speaking"));
}

#[test]
#[ignore = "Read-only probe of the visible Discord window"]
fn visible_room_probe() {
    let start = std::time::Instant::now();
    let initial = snapshot(None).expect("Open a Discord chat first");
    assert!(initial.lines.is_empty());
    let room = snapshot(initial.targets.first()).unwrap();
    eprintln!(
        "people={} visible rows={} composer={} duration={:?}",
        room.people.len(),
        room.lines.len(),
        !room.targets.is_empty(),
        start.elapsed()
    );
    assert!(!room.targets.is_empty());
    eprintln!(
        "speakers={} media={} authors={} timestamps={} noise={}",
        room.people.iter().filter(|p| p.speaking).count(),
        room.media.iter().flatten().count(),
        room.lines.iter().filter(|l| !l.starts_with('\t')).count(),
        room.lines
            .iter()
            .filter(|l| l.split('\t').nth(1).is_some_and(|s| !s.is_empty()))
            .count(),
        room.lines
            .iter()
            .filter(|l| l.contains("Click to react") || l.contains("Modify Attachment"))
            .count()
    );
    eprintln!(
        "shares={} multiple={}",
        room.people.iter().filter(|p| p.streaming).count(),
        room.multiple_editors
    );
}
