//! The video export that `beta` and `nle` share: it draws the frames of a
//! terminal recording and encodes them into an MP4 or a GIF with FFmpeg.
//!
//! [`export_video`] is the one entrance. It takes a [`Source`], which is what
//! the video shows, and the [`Settings`], which say how it looks. The crate
//! holds the fonts, the layout and the draw of a frame, the annotations, the
//! zooms, the chapters of an MP4, and the pipe to FFmpeg.
//!
//! The module [`annotation`] holds the types of an annotation. It also holds
//! the rules that the video shares with `beta play`, which draws the text
//! annotations into the cells of a terminal. The module [`zoom`] holds the type
//! of a zoom, and the rules that give the view of the terminal at a time. `beta
//! play` cannot scale a terminal, thus it uses only the dim of that view. The module
//! [`cursor`] holds the rules of the cursor of a frame, which the video shares with the
//! preview of `nle`. The module [`cursor_design`] holds the numbers of the look of the
//! cursor, which the HTML player of `beta` and the preview of `nle` also take.
//!
//! The crate does not read a recording file, and it writes nothing to stdout. It
//! gives each step of the export to a callback as a [`Progress`], and the caller
//! writes the text of its report. When the environment holds `BETA_DEBUG`, an
//! export writes the status bar of `tmux` that it found to stderr.

#![deny(clippy::print_stdout)]

pub mod annotation;
mod annotation_layer;
mod canvas;
pub mod cursor;
pub mod cursor_design;
mod cursor_layer;
mod highlight_layer;
mod layout;
mod rounded_box;
mod source;
mod text;
mod tmux;
mod video;
pub mod zoom;
mod zoom_layer;

pub use canvas::{Area, Canvas, Color, TextStyle, MAX_TEXT_CHARS, MAX_TEXT_SIZE};
pub use source::{Chapter, Event, EventType, Source};
pub use video::{export_video, Frame, FrameHook, Grid, Progress, Resolution, Settings};
