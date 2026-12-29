//! The cursor settings that no standard escape sequence sets, and the private
//! OSC sequence that holds them.
//!
//! The `cursor` filter of `nle` writes the sequence into a recording, and each
//! exporter of `beta` reads it. This module is the one place that knows its
//! number, its fields, and its reset. A real terminal ignores the sequence.
//!
//! | Sequence | Effect |
//! | --- | --- |
//! | `OSC 7990 ; name=value ; … ST` | Sets each setting that a field names. Each other setting stays. |
//! | `OSC 7990 ST` | Sets each setting back to its default. |
//!
//! RIS and a soft reset (DECSTR or DECSCL) also set each setting back to its
//! default, as they do with the shape and the blink of the cursor.
//!
//! | Name | Value | Default |
//! | --- | --- | --- |
//! | `blink-rate` | The number of blinks in each second, from 0.1 to 10. | 1 |
//!
//! A value is a word or a decimal number: digits, and then at most one point
//! with digits after it. A value holds no `;`. A reader ignores a field with a
//! name that it does not know, a field with no `=`, and a field with a value that
//! the setting does not have. It reads the other fields of the same sequence.
//! Thus a new setting needs only a new name. The last field of a name counts.
//!
//! The HTML player of `beta export web` has a reader of its own, in JavaScript.
//! It gets the number, the names, and the limits from this module.

use std::fmt;

/// The number of the private OSC sequence, as the sequence holds it.
pub const OSC_NUMBER: &str = "7990";

/// The sequence that sets each cursor setting back to its default.
pub const RESET: &str = "\x1b]7990\x1b\\";

/// The name of the field that holds the [`BlinkRate`].
pub const BLINK_RATE: &str = "blink-rate";

/// How often a blinking cursor blinks: the number of blinks in each second. In
/// each blink, the cursor is on for the first half of the time, and then it is
/// off. The rate has no effect on a steady cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlinkRate(f64);

/// A rate is never NaN, because [`BlinkRate::new`] refuses it. Thus each rate is
/// equal to itself.
impl Eq for BlinkRate {}

impl BlinkRate {
    /// The lowest rate, in blinks for each second.
    pub const MIN: f64 = 0.1;
    /// The highest rate, in blinks for each second.
    pub const MAX: f64 = 10.0;

    /// The rate of `blinks` for each second, or `None` when it is not from
    /// [`BlinkRate::MIN`] to [`BlinkRate::MAX`].
    pub fn new(blinks: f64) -> Option<Self> {
        (Self::MIN..=Self::MAX)
            .contains(&blinks)
            .then_some(Self(blinks))
    }

    /// The number of blinks in each second.
    pub fn get(self) -> f64 {
        self.0
    }

    /// The sequence that sets this rate, and no other setting.
    pub fn sequence(self) -> String {
        sequence_of(&[self.field()], ST)
    }

    /// The field of the sequence that holds this rate.
    fn field(self) -> String {
        format!("{BLINK_RATE}={self}")
    }
}

impl Default for BlinkRate {
    /// One blink for each second, which is the rate of xterm.js.
    fn default() -> Self {
        Self(1.0)
    }
}

impl fmt::Display for BlinkRate {
    /// Writes the number of blinks for each second as a decimal number, which
    /// each reader of the sequence can read back with no loss.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The value of each cursor setting. The default is that of a new terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CursorSettings {
    /// How often the cursor blinks.
    pub blink_rate: BlinkRate,
}

impl CursorSettings {
    /// The sequence that brings a terminal with the default settings to these
    /// settings. It is empty when each setting is the default.
    pub fn sequence(self) -> String {
        let mut fields = Vec::new();
        if self.blink_rate != BlinkRate::default() {
            fields.push(self.blink_rate.field());
        }
        sequence_of(&fields, ST)
    }
}

/// What one private OSC sequence does to the cursor settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change<'a> {
    /// The sequence sets each setting back to its default.
    Reset,
    /// The sequence holds these fields, each in the form `name=value`.
    Set(Vec<&'a str>),
}

impl<'a> Change<'a> {
    /// The change of the OSC sequence with `text` between its introducer and its
    /// terminator, or `None` when it is a different OSC sequence.
    pub fn parse(text: &'a str) -> Option<Self> {
        let (number, fields) = text.split_once(';').unwrap_or((text, ""));
        if number != OSC_NUMBER {
            return None;
        }
        Some(if fields.is_empty() {
            Self::Reset
        } else {
            Self::Set(fields.split(';').collect())
        })
    }

    /// Makes this change in `settings`.
    pub fn apply_to(&self, settings: &mut CursorSettings) {
        let fields = match self {
            Self::Reset => {
                *settings = CursorSettings::default();
                return;
            }
            Self::Set(fields) => fields,
        };
        for (name, value) in fields.iter().filter_map(|field| field.split_once('=')) {
            if name == BLINK_RATE {
                if let Some(rate) = read_decimal(value).and_then(BlinkRate::new) {
                    settings.blink_rate = rate;
                }
            }
        }
    }

    /// The sequence of this change without the fields that have the name `name`,
    /// with `terminator` at its end. It is `None` when the change has no such
    /// field, and it is empty when the change has no other field. An empty field
    /// does not stay, because alone it is the text of the reset.
    pub fn without(&self, name: &str, terminator: &str) -> Option<String> {
        let Self::Set(fields) = self else {
            return None;
        };
        let has_name = |field: &str| {
            field
                .split_once('=')
                .is_some_and(|(other, _)| other == name)
        };
        if !fields.iter().any(|field| has_name(field)) {
            return None;
        }
        let kept: Vec<&str> = fields
            .iter()
            .copied()
            .filter(|field| !field.is_empty() && !has_name(field))
            .collect();
        Some(sequence_of(&kept, terminator))
    }
}

/// The terminator of each sequence that this module writes on its own.
const ST: &str = "\x1b\\";

/// The sequence with `fields`, or an empty text when there is no field. The
/// sequence with no field is the reset, thus this function must not write it.
fn sequence_of(fields: &[impl AsRef<str>], terminator: &str) -> String {
    if fields.is_empty() {
        return String::new();
    }
    let mut text = format!("\x1b]{OSC_NUMBER}");
    for field in fields {
        text.push(';');
        text.push_str(field.as_ref());
    }
    text.push_str(terminator);
    text
}

/// The decimal number that `text` holds: digits, and then at most one point with
/// digits after it. Each other form gives `None`, for example `1e3`, `.5`, and
/// `inf`, thus a reader in a different language can obey the same rule.
fn read_decimal(text: &str) -> Option<f64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let has_digits =
        |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !(has_digits(whole) && has_digits(fraction)) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests;
