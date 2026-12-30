//! The design of the cursor: how large its parts are, how strong its effects are, and
//! how long its animations last.
//!
//! The draw of a video and the HTML player of `beta export web` take these values
//! from here, thus a cursor looks the same in both. The module
//! [`termstate::cursor_settings`] holds the settings that select them.
//!
//! Each length is a part of the size of the terminal text, as an `em` of CSS is.

/// The thickness of a thin line: a thin underline, a thin bar, and an outline.
pub const LINE: f64 = 1.0 / 12.0;

/// The radius of the corners of a rounded block.
pub const BLOCK_RADIUS: f64 = 1.5 / 12.0;

/// The time of one pulse and of one bounce, in seconds.
pub const ANIMATION_TIME: f64 = 1.0;

/// The smallest size of a cursor that pulses, as a part of its full size.
pub const PULSE_SIZE: f64 = 0.6;

/// The size of a cursor that bounces, as a part of its full size.
pub const BOUNCE_SIZE: f64 = 0.75;

/// How far a glow goes from the edge of the cursor.
pub const GLOW_REACH: f64 = 3.0 / 12.0;

/// The opacity of a glow at the edge of the cursor. It decreases to 0 at
/// [`GLOW_REACH`].
pub const GLOW_OPACITY: f64 = 0.6;

/// How far a shadow is to the right of the cursor and below it.
pub const SHADOW_OFFSET: f64 = 1.0 / 12.0;

/// The width of the soft edge of a shadow.
pub const SHADOW_BLUR: f64 = 2.0 / 12.0;

/// The opacity of a shadow inside its soft edge. A shadow is black.
pub const SHADOW_OPACITY: f64 = 0.6;

/// Below this opacity, the character below a filled cursor can keep its text
/// color. An opaque cursor shows it in the background color, and a cursor near
/// that opacity does too, thus a smooth blink does not change it near each peak.
pub const TEXT_COLOR_OPACITY: f64 = 0.75;
