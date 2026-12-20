//! Pixo's own interface toolkit: Direct2D drawing, DirectWrite text, DirectComposition windows, and a small
//! immediate-mode layer for input, motion and widgets. No framework underneath: a frame is drawn only when
//! something changed, and at rest the app draws nothing at all.

pub mod anim;
mod cache;
pub mod direct;
pub mod canvas;
pub mod color;
pub mod edit;
pub mod geom;
pub mod gfx;
pub mod image;
pub mod path;
pub mod text;
pub mod ui;
pub mod win;

pub use anim::{Ease, Spring, SpringStyle, Tween};
pub use cache::Key;
pub use canvas::{Canvas, Cap, Join, Stroke};
pub use edit::{EditResult, EditState, EditStyle};
pub use color::{argb, black, rgb, stop, white, Color, Paint, Stop};
pub use geom::{clamp01, lerp, pt, rect, remap, size, Point, Rect, Size};
pub use gfx::{Gfx, Offscreen, Surface};
pub use image::{Fit, Image, Pixels};
pub use path::{Geometry, PathBuilder};
pub use text::{Align, Font, TextLayout, TextStyle};
pub use ui::{id, mix, vk, Cursor, Id, Input, KeyPress, Response, Scroll, Tip, Ui, UiState, LEFT, MIDDLE, RIGHT};
