//! The heavy helpers Pixo doesn't ship: yt-dlp, QuickJS and ffmpeg, fetched into `<data>\tools` the first time a
//! feature needs them (Downloads, the Toolbox's sound and video actions). Official release builds only, each checked
//! against the SHA-256 its publisher lists before it's put in place. Nothing here runs by itself: a feature calls
//! `ensure_tool` when the user asks for something that needs the tool.

use crate::hash::{hex, sha256_file};
use crate::Cancel;
use pixo_core::http::{self, Request};
use pixo_core::{log, log_err};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

mod binaries;
pub(crate) use binaries::checked_ffmpeg;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Videos and music from about 1,800 sites.
    #[default]
    YtDlp,
    /// The small JavaScript engine yt-dlp needs for YouTube's full list of qualities.
    QuickJs,
    /// Joins picture and sound, converts sound and video (ffmpeg.exe, ffprobe.exe and their libraries).
    Ffmpeg,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    Waiting,
    #[default]
    Checking,
    Downloading,
    Verifying,
    Unpacking,
}

/// Where a fetch is. `total`: the download's size when the server says it.
#[derive(Clone, Debug, Default)]
pub struct ToolProgress {
    pub tool: Tool,
    pub step: Step,
    pub done: u64,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolError {
    /// No internet (or the server can't be reached): say so and let the user try again later.
    Offline(String),
    Cancelled,
    /// Anything else, in plain words (a checksum that doesn't match, a full disk…).
    Failed(String),
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ToolError::Offline(_) => f.write_str("No internet connection: this needs a one-time download"),
            ToolError::Cancelled => f.write_str("Cancelled"),
            ToolError::Failed(why) => f.write_str(why),
        }
    }
}

const ARM: bool = cfg!(target_arch = "aarch64");
const YTDLP_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const FFMPEG_BASE: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest";
const QUICKJS_API: &str = "https://api.github.com/repos/quickjs-ng/quickjs/releases/latest";
// (the x64 build of QuickJS: it runs on Windows on ARM too)
const QUICKJS_ASSET: &str = "qjs-windows-x86_64.exe";

fn ytdlp_asset() -> &'static str {
    if ARM {
        "yt-dlp_arm64.exe"
    } else {
        "yt-dlp.exe"
    }
}

fn ffmpeg_asset() -> &'static str {
    if ARM {
        "ffmpeg-master-latest-winarm64-gpl-shared.zip"
    } else {
        "ffmpeg-master-latest-win64-gpl-shared.zip"
    }
}

/// Where the tool's program is (or will be): `<data>\tools\yt-dlp.exe`, `…\qjs.exe`, `…\ffmpeg\ffmpeg.exe`. Instant.
pub fn tool_path(tool: Tool) -> PathBuf {
    let dir = pixo_core::paths::tools_dir();
    match tool {
        Tool::YtDlp => dir.join("yt-dlp.exe"),
        Tool::QuickJs => dir.join("qjs.exe"),
        Tool::Ffmpeg => dir.join("ffmpeg").join("ffmpeg.exe"),
    }
}

/// The folder ffmpeg.exe and ffprobe.exe live in (what yt-dlp's `--ffmpeg-location` wants). Instant.
pub fn ffmpeg_dir() -> PathBuf {
    pixo_core::paths::tools_dir().join("ffmpeg")
}

/// True when the tool is there. Instant (one look at the disk).
pub fn is_ready(tool: Tool) -> bool {
    let present = |p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0);
    present(tool_path(tool)) && (tool != Tool::Ffmpeg
        || (present(ffmpeg_dir().join("ffprobe.exe")) && present(ffmpeg_dir().join(binaries::RECORD))))
}

/// The tool's path, fetched first when it's missing. BLOCKS (seconds to minutes: yt-dlp is about 20 MB, ffmpeg
/// about 100 MB): call it from a worker thread. `progress` is called from that thread; setting `cancel` stops it
/// within a moment and leaves nothing half-made behind.
pub fn ensure_tool(tool: Tool, progress: &mut dyn FnMut(&ToolProgress), cancel: &Cancel) -> Result<PathBuf, ToolError> {
    fetch_tool(tool, false, progress, cancel)
}

/// `ensure_tool`, and with `force` the newest build is fetched even when one is there (yt-dlp needs a fresh build now
/// and then, as sites change). The one in place stays until the new one is whole and checked. BLOCKS.
pub fn fetch_tool(tool: Tool, force: bool, progress: &mut dyn FnMut(&ToolProgress), cancel: &Cancel) -> Result<PathBuf, ToolError> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    // The staging directory is shared. A second job must be able to stop
    // without waiting for a large archive to finish on another thread.
    let mut notified = false;
    let _guard = loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ToolError::Cancelled);
        }
        match ONE_AT_A_TIME.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                if !notified {
                    progress(&ToolProgress { tool, step: Step::Waiting, ..Default::default() });
                    notified = true;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        }
    };
    let path = tool_path(tool);
    if !force && is_ready(tool) && (tool != Tool::Ffmpeg || checked_ffmpeg(cancel).is_some()) {
        return Ok(path);
    }
    if cancel.load(Ordering::Relaxed) { return Err(ToolError::Cancelled); }
    // Never empty a pre-existing folder or unpack into somebody else's files.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let staging = pixo_core::paths::tools_dir().join(format!(".fetch-{}-{stamp}", std::process::id()));
    fs::create_dir(&staging).map_err(|e| ToolError::Failed(format!("The tools folder can't be written ({e})")))?;
    let result = fetch(tool, &staging, progress, cancel);
    let _ = fs::remove_dir_all(&staging);
    match &result {
        Ok(()) => log!("tools: {tool:?} fetched"),
        Err(ToolError::Cancelled) => {}
        Err(e) => log_err!("tools: {tool:?} not fetched: {e:?}"),
    }
    result.map(|()| path)
}

/// How big the tool's download is, asked of the server without fetching it. BLOCKS (one short request).
pub fn remote_size(tool: Tool) -> Result<u64, ToolError> {
    let url = match tool {
        Tool::YtDlp => format!("{YTDLP_BASE}/{}", ytdlp_asset()),
        Tool::Ffmpeg => format!("{FFMPEG_BASE}/{}", ffmpeg_asset()),
        Tool::QuickJs => quickjs_release()?.0,
    };
    let res = http::send(&Request { method: "HEAD".into(), ..Request::get(&url) }).map_err(net)?;
    if !res.ok() {
        return Err(ToolError::Failed(format!("The download server answered {}", res.status)));
    }
    res.header("content-length").and_then(|v| v.trim().parse().ok()).ok_or_else(|| ToolError::Failed("The download server didn't say the size".into()))
}

fn net(e: String) -> ToolError {
    // (pixo_core::http's wording for "couldn't reach it")
    if ["server not found", "couldn't connect", "timed out", "connection lost"].iter().any(|w| e.contains(w)) {
        ToolError::Offline(e)
    } else {
        ToolError::Failed(format!("The download failed ({e})"))
    }
}

fn get_text(url: &str) -> Result<String, ToolError> {
    let res = http::send_limited(&Request::get(url), 4 << 20).map_err(net)?;
    if res.ok() {
        Ok(res.text())
    } else {
        Err(ToolError::Failed(format!("The download server answered {}", res.status)))
    }
}

/// The checksum a `SHA2-256SUMS`-style list gives for `name` ("<hex>  name" or "<hex> *name" a line).
fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let (sum, file) = (parts.next()?, parts.last()?);
        (file.trim_start_matches('*') == name && sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then(|| sum.to_ascii_lowercase())
    })
}

/// (download address, sha-256) of QuickJS's newest build, from GitHub's own record of the file.
fn quickjs_release() -> Result<(String, String), ToolError> {
    quickjs_asset(&get_text(QUICKJS_API)?).ok_or_else(|| ToolError::Failed("No QuickJS build with a checksum was found".into()))
}

fn quickjs_asset(release_json: &str) -> Option<(String, String)> {
    let release: serde_json::Value = serde_json::from_str(release_json).ok()?;
    let asset = release["assets"].as_array()?.iter().find(|a| a["name"] == QUICKJS_ASSET)?;
    let url = asset["browser_download_url"].as_str()?;
    let digest = asset["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase();
    // (only GitHub's own download address is followed)
    (url.starts_with("https://github.com/quickjs-ng/quickjs/releases/download/") && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())).then(|| (url.to_string(), digest))
}

fn download_checked(tool: Tool, url: &str, sum: &str, dest: &Path, progress: &mut dyn FnMut(&ToolProgress), cancel: &Cancel) -> Result<(), ToolError> {
    let stopped = || cancel.load(Ordering::Relaxed);
    let mut last = None::<std::time::Instant>;
    http::download(url, dest, &mut |done, total| {
        // Show the first bytes even on slow links, then at most five updates/second.
        if last.is_none_or(|at| at.elapsed().as_millis() >= 200) || Some(done) == total {
            last = Some(std::time::Instant::now());
            progress(&ToolProgress { tool, step: Step::Downloading, done, total });
        }
        !stopped()
    })
    .map_err(|e| if stopped() || e == "cancelled" { ToolError::Cancelled } else { net(e) })?;
    progress(&ToolProgress { tool, step: Step::Verifying, ..Default::default() });
    let got = sha256_file(dest, &stopped).map(|h| hex(&h));
    if stopped() {
        return Err(ToolError::Cancelled);
    }
    if got.as_deref() != Some(sum) || fs::metadata(dest).map_or(0, |m| m.len()) == 0 {
        return Err(ToolError::Failed("The download doesn't match its checksum (try again)".into()));
    }
    Ok(())
}

fn fetch(tool: Tool, staging: &Path, progress: &mut dyn FnMut(&ToolProgress), cancel: &Cancel) -> Result<(), ToolError> {
    let failed = |what: &str, e: std::io::Error| ToolError::Failed(format!("{what} ({e})"));
    progress(&ToolProgress { tool, ..Default::default() });
    let (url, sum) = match tool {
        Tool::YtDlp => {
            let sums = get_text(&format!("{YTDLP_BASE}/SHA2-256SUMS"))?;
            (format!("{YTDLP_BASE}/{}", ytdlp_asset()), checksum_for(&sums, ytdlp_asset()).ok_or_else(|| ToolError::Failed("No checksum is published for yt-dlp".into()))?)
        }
        Tool::Ffmpeg => {
            let sums = get_text(&format!("{FFMPEG_BASE}/checksums.sha256"))?;
            (format!("{FFMPEG_BASE}/{}", ffmpeg_asset()), checksum_for(&sums, ffmpeg_asset()).ok_or_else(|| ToolError::Failed("No checksum is published for ffmpeg".into()))?)
        }
        Tool::QuickJs => quickjs_release()?,
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(ToolError::Cancelled);
    }
    let file = staging.join(if tool == Tool::Ffmpeg { "ffmpeg.zip" } else { "tool.exe" });
    // a "latest" build can be replaced while it's fetched (its checksum then changes): the caller tries again
    download_checked(tool, &url, &sum, &file, progress, cancel)?;

    let target = tool_path(tool);
    if tool != Tool::Ffmpeg {
        return replace_file(&file, &target).map_err(|e| failed("The tool couldn't be put in place", e));
    }

    // ffmpeg: the programs and libraries of the build's bin folder (ffplay, a player, is left out) and its licence
    progress(&ToolProgress { tool, step: Step::Unpacking, ..Default::default() });
    let fresh = staging.join("ffmpeg");
    fs::create_dir_all(&fresh).map_err(|e| failed("The tools folder can't be written", e))?;
    let stopped = || cancel.load(Ordering::Relaxed);
    let mut reader = crate::zip::ZipReader::open(&file).map_err(unzip_error)?;
    let entries = std::mem::take(&mut reader.entries);
    for e in entries.iter().filter(|e| !e.is_dir) {
        let Some(name) = ffmpeg_keeps(&e.name) else { continue };
        let mut out = fs::File::create_new(fresh.join(name)).map_err(|e| failed("The tools folder can't be written", e))?;
        reader.extract(e, &mut out, &stopped).map_err(unzip_error)?;
    }
    drop(reader);
    if !fresh.join("ffmpeg.exe").is_file() || !fresh.join("ffprobe.exe").is_file() {
        return Err(ToolError::Failed("The FFmpeg download is incomplete".into()));
    }
    binaries::record(&fresh, cancel)?;
    let dir = ffmpeg_dir();
    let old = staging.join("ffmpeg.old");
    if dir.exists() {
        fs::rename(&dir, &old).map_err(|e| failed("ffmpeg is in use: close what's using it and try again", e))?;
    }
    if let Err(e) = fs::rename(&fresh, &dir) {
        let _ = fs::rename(&old, &dir); // (the one that was there goes back)
        return Err(failed("The tool couldn't be put in place", e));
    }
    Ok(())
}

/// The name a file of the ffmpeg build is kept under, `None` for the ones left out. Only a bare file name ever comes
/// out, so nothing in the zip can land outside the tools folder.
fn ffmpeg_keeps(entry: &str) -> Option<&str> {
    let mut parts = entry.split('/').filter(|p| !p.is_empty());
    let (_root, second, third, fourth) = (parts.next()?, parts.next()?, parts.next(), parts.next());
    let name = match (second, third, fourth) {
        ("LICENSE.txt", None, None) => second,
        ("bin", Some(file), None) if binaries::runtime(file) => file,
        _ => return None,
    };
    (crate::zip::safe_relative(name).is_some_and(|p| p.components().count() == 1) && !name.contains('\\')).then_some(name)
}

fn unzip_error(e: crate::zip::ZipError) -> ToolError {
    match e {
        crate::zip::ZipError::Cancelled => ToolError::Cancelled,
        other => ToolError::Failed(format!("The ffmpeg download couldn't be unpacked ({other:?})")),
    }
}

fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    // (rename replaces a file that's there; a running yt-dlp refuses, and the old one stays)
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_checksum_lists() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let sums = format!("{a}  yt-dlp\n{b}  yt-dlp.exe\r\n{a} *yt-dlp_arm64.exe\nnot-a-sum  other.exe\n\n");
        assert_eq!(checksum_for(&sums, "yt-dlp.exe"), Some("b".repeat(64)));
        assert_eq!(checksum_for(&sums, "yt-dlp_arm64.exe"), Some(a.clone()));
        assert_eq!(checksum_for(&sums, "yt-dlp"), Some(a));
        assert_eq!(checksum_for(&sums, "other.exe"), None);
        assert_eq!(checksum_for(&sums, "missing.exe"), None);
        assert_eq!(checksum_for("", "x"), None);
    }

    #[test]
    fn reads_the_quickjs_release() {
        let d = "c".repeat(64);
        let json = |url: &str, digest: &str| {
            format!(r#"{{"tag_name":"v0.10.1","assets":[{{"name":"qjs-linux-x86_64","browser_download_url":"https://x/y","digest":"sha256:{d}"}},{{"name":"qjs-windows-x86_64.exe","browser_download_url":"{url}","digest":"{digest}"}}]}}"#)
        };
        let good = "https://github.com/quickjs-ng/quickjs/releases/download/v0.10.1/qjs-windows-x86_64.exe";
        assert_eq!(quickjs_asset(&json(good, &format!("sha256:{d}"))), Some((good.to_string(), d.clone())));
        assert_eq!(quickjs_asset(&json("https://evil.example/qjs-windows-x86_64.exe", &format!("sha256:{d}"))), None);
        assert_eq!(quickjs_asset(&json(good, "md5:abc")), None);
        assert_eq!(quickjs_asset(&json(good, "sha256:short")), None);
        assert_eq!(quickjs_asset("{}"), None);
        assert_eq!(quickjs_asset("not json"), None);
    }

    #[test]
    fn keeps_only_the_programs_of_the_ffmpeg_build() {
        let root = "ffmpeg-master-latest-win64-gpl-shared";
        assert_eq!(ffmpeg_keeps(&format!("{root}/bin/ffmpeg.exe")), Some("ffmpeg.exe"));
        assert_eq!(ffmpeg_keeps(&format!("{root}/bin/avcodec-63.dll")), Some("avcodec-63.dll"));
        assert_eq!(ffmpeg_keeps(&format!("{root}/LICENSE.txt")), Some("LICENSE.txt"));
        for left_out in ["bin/ffplay.exe", "bin/FFPLAY.EXE", "doc/ffmpeg.html", "include/libavcodec/avcodec.h", "lib/avcodec.lib", "bin/sub/x.dll", "bin/..", "bin/a:b", "bin/x\\..\\y"] {
            assert_eq!(ffmpeg_keeps(&format!("{root}/{left_out}")), None, "{left_out}");
        }
        assert_eq!(ffmpeg_keeps("ffmpeg.exe"), None);
        assert_eq!(ffmpeg_keeps(""), None);
    }

    #[test]
    fn paths_and_errors() {
        let _ = crate::test_dir("heavy-paths");
        assert!(tool_path(Tool::YtDlp).ends_with("tools/yt-dlp.exe"));
        assert!(tool_path(Tool::Ffmpeg).ends_with("tools/ffmpeg/ffmpeg.exe") && tool_path(Tool::Ffmpeg).starts_with(ffmpeg_dir()));
        assert!(!is_ready(Tool::QuickJs));
        assert_eq!(net("server not found (WinHttpSendRequest 12007)".into()), ToolError::Offline("server not found (WinHttpSendRequest 12007)".into()));
        assert!(matches!(net("failed (x 1)".into()), ToolError::Failed(_)));
        assert!(ToolError::Offline(String::new()).to_string().contains("No internet"));
    }

    // The ones below talk to the internet: `cargo test -p pixo-tools -- --include-ignored`. Sizes only: nothing is fetched.

    #[test]
    #[ignore]
    fn live_sizes_and_checksums_are_published() {
        for (tool, least) in [(Tool::YtDlp, 5_000_000u64), (Tool::Ffmpeg, 40_000_000), (Tool::QuickJs, 500_000)] {
            let started = std::time::Instant::now();
            let size = remote_size(tool).unwrap_or_else(|e| panic!("{tool:?}: {e:?}"));
            println!("{tool:?}: {size} bytes to fetch ({} ms)", started.elapsed().as_millis());
            assert!(size > least, "{tool:?} is {size} bytes");
        }
        let sums = get_text(&format!("{YTDLP_BASE}/SHA2-256SUMS")).expect("yt-dlp sums");
        assert!(checksum_for(&sums, ytdlp_asset()).is_some());
        let sums = get_text(&format!("{FFMPEG_BASE}/checksums.sha256")).expect("ffmpeg sums");
        assert!(checksum_for(&sums, ffmpeg_asset()).is_some());
        assert!(quickjs_release().is_ok());
    }
}
