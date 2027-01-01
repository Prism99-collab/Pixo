//! What every part of Pixo shares: where its data lives, the log, settings, saved files, HTTP, secrets, words.

pub mod http;
pub mod import;
pub mod loc;
pub mod log;
pub mod paths;
pub mod profiles;
pub mod secret;
pub mod settings;
pub mod store;
pub mod time;
pub mod visualizer;

use std::sync::Arc;

/// Called by a background service after its state changed, from any thread. The app turns it into one
/// repaint on the UI thread; calling it many times in a row costs one frame.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// A wake that does nothing (tests, tools).
pub fn no_wake() -> Wake {
    Arc::new(|| {})
}

/// Tests never touch the real data folder: the first call points `PIXO_DATA` at a scratch folder under the build
/// folder, and every call hands out a fresh empty folder inside it.
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> std::path::PathBuf {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let root = option_env!("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("pixo-core-tests");
        let _ = std::fs::remove_dir_all(&root);
        std::env::set_var("PIXO_DATA", root.join("data"));
    });
    let dir = paths::data_dir().parent().map(|root| root.join(name)).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}
