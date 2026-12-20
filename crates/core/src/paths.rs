//! Where Pixo keeps things. Pixo 3 has its own folder, so the Pixo 2 install beside it is never touched.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DATA: OnceLock<PathBuf> = OnceLock::new();

/// `%APPDATA%\Pixo3`, or the folder in `PIXO_DATA` (a test copy with its own data).
pub fn data_dir() -> &'static Path {
    DATA.get_or_init(|| {
        let dir = match std::env::var_os("PIXO_DATA") {
            Some(d) if !d.is_empty() => PathBuf::from(d),
            _ => PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Pixo3"),
        };
        let _ = std::fs::create_dir_all(&dir);
        dir
    })
}

/// True when `PIXO_DATA` picked the folder: nothing is set up in Windows (no startup task, no hotkeys stolen).
pub fn is_test_copy() -> bool {
    std::env::var_os("PIXO_DATA").is_some_and(|d| !d.is_empty())
}

/// A file or folder inside the data folder.
pub fn data(name: &str) -> PathBuf {
    data_dir().join(name)
}

/// Pixo 2's data folder (`%APPDATA%\Pixo`): read once to bring settings over, never written.
pub fn legacy_data_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Pixo")
}

/// The folder Pixo.exe runs from.
pub fn install_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

/// Heavy helpers fetched the first time they're needed (yt-dlp, ffmpeg, speech models): `<data>\tools`.
pub fn tools_dir() -> PathBuf {
    let dir = data("tools");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn downloads_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads")
}
