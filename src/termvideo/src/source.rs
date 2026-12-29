//! What a video shows: the parts of a recording that the frames and the chapters
//! come from.

use serde::{Deserialize, Serialize};

use crate::annotation::Annotation;
use crate::zoom::Zoom;

/// A recording, as the video export reads it.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    /// The number of columns of the terminal.
    pub columns: u16,
    /// The number of rows of the terminal.
    pub rows: u16,
    /// The length of the video, in seconds.
    pub duration: f64,
    /// The events, in the order of their time.
    pub events: &'a [Event],
    /// The chapters, in any order.
    pub chapters: &'a [Chapter],
    /// The annotations. [`in_draw_order`](crate::annotation::in_draw_order) and
    /// [`highlights_in_draw_order`](crate::annotation::highlights_in_draw_order)
    /// give which one goes over another one.
    pub annotations: &'a [Annotation],
    /// The zooms, in any order. [`ZoomTrack`](crate::zoom::ZoomTrack) gives the
    /// view of the terminal at each time.
    pub zooms: &'a [Zoom],
}

/// An event of a recording: data that the terminal got from the program, or
/// from the keyboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    /// The time in seconds from the start of the recording.
    pub time: f64,
    /// Where the data came from.
    #[serde(rename = "type")]
    pub event_type: EventType,
    /// The text, with its escape sequences.
    pub data: String,
}

/// Where the data of an event came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventType {
    /// The program wrote the data. Only these events change a frame.
    #[serde(rename = "o")]
    Output,
    /// The user typed the data.
    #[serde(rename = "i")]
    Input,
}

/// A chapter of a recording: a labeled time where a part of the recording starts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    /// The time in seconds from the start of the recording.
    pub time: f64,
    /// The name of the chapter.
    pub label: String,
}
