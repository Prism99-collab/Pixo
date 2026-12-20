//! What's playing (Windows' media sessions and the browser extension), lyrics, song recognition.
//!
//! - [`media::Media`]: every player Windows or the extension knows, and the one in front. Events in, a cheap
//!   `snapshot()` out; one worker thread, asleep until something changes.
//! - [`weblink::WebLink`]: the local WebSocket the "Pixo Media" browser extension talks to.
//! - [`lyrics`]: LRCLIB lookups, the cache on this PC, LRC parsing (blocking calls: from a worker thread).
//! - [`songid`]: "what's this song?" (listens to the PC or the room, asks Shazam).
//! - [`tidy`], [`art`]: titles the way a person would say them; a cover's colours and black bars.

pub mod art;
pub mod lyrics;
pub mod media;
pub mod playhead;
pub mod songid;
pub mod tidy;
mod util;
pub mod weblink;

pub use media::{Media, Player, Repeat, Snapshot};
pub use weblink::{WebLink, WebPage, WebTab};
