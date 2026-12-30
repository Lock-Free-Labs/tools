//! The cursor settings that no standard escape sequence sets, and the private
//! OSC sequence that holds them.
//!
//! The `cursor` filter of `nle` writes the sequence into a recording. The video
//! export, the web export, and the preview pane of `nle` read it. This module is the
//! one place that knows its number, its fields, and its reset. A real terminal
//! ignores the sequence.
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
//! | `shape` | `standard`, `rounded-block`, or `circle`. | `standard` |
//! | `size` | `thin`, `half`, or `full`. | `thin` |
//! | `fill` | `filled` or `outline`. | `filled` |
//! | `opacity` | A number from 0 to 1. | 1 |
//! | `effect` | `none`, `glow`, or `shadow`. | `none` |
//! | `blink-rate` | The number of blinks in each second, from 0.1 to 10. | 1 |
//! | `blink-style` | `hard` or `smooth`. | `hard` |
//! | `animation` | `none`, `pulse`, or `bounce`. | `none` |
//!
//! A value is a word or a decimal number: digits, and then at most one point
//! with digits after it. A value holds no `;`. A reader ignores a field with a
//! name that it does not know, a field with no `=`, and a field with a value that
//! the setting does not have. It reads the other fields of the same sequence.
//! Thus a new setting needs only a new name. The last field of a name counts.
//!
//! The HTML player of `beta export web` has a reader of its own, in JavaScript.
//! It gets the number, the names, the words, and the limits from [`OSC_NUMBER`] and
//! [`RULES`], thus it obeys each setting.

use std::fmt;
use std::str::FromStr;

/// The number of the private OSC sequence, as the sequence holds it.
pub const OSC_NUMBER: &str = "7990";

/// The sequence that sets each cursor setting back to its default.
pub const RESET: &str = "\x1b]7990\x1b\\";

/// The name of the field that holds the [`BlinkRate`].
const BLINK_RATE: &str = "blink-rate";

/// The name and the values of one setting, for a reader of the sequence that is not
/// in Rust.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rule {
    /// The name of the field that holds the setting.
    pub name: &'static str,
    /// The values that the setting has.
    pub values: Values,
}

/// The values that a setting has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Values {
    /// One of these words. The first one is the default.
    Words(&'static [&'static str]),
    /// A decimal number from `min` to `max`.
    Number { min: f64, max: f64, default: f64 },
}

/// Defines a setting whose value is one of some words. The first word is the
/// default.
macro_rules! word_setting {
    (
        $(#[$doc:meta])*
        $name:ident { $(#[$first_doc:meta])* $first:ident = $first_word:literal,
            $($(#[$value_doc:meta])* $value:ident = $word:literal,)+ }
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub enum $name {
            $(#[$first_doc])*
            #[default]
            $first,
            $($(#[$value_doc])* $value,)+
        }

        impl $name {
            /// The word of each value. The first one is the default.
            const WORDS: &[&str] = &[$first_word, $($word),+];
            const VALUES: Values = Values::Words(Self::WORDS);
        }

        impl fmt::Display for $name {
            /// Writes the word of the value.
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(match self {
                    Self::$first => $first_word,
                    $(Self::$value => $word,)+
                })
            }
        }

        impl FromStr for $name {
            type Err = String;

            fn from_str(text: &str) -> Result<Self, String> {
                match text {
                    $first_word => Ok(Self::$first),
                    $($word => Ok(Self::$value),)+
                    _ => Err(format!(
                        "\"{text}\" is not one of {}",
                        Self::WORDS.join(", ")
                    )),
                }
            }
        }
    };
}

word_setting! {
    /// A shape of the cursor that DECSCUSR does not have.
    CustomShape {
        /// The shape that DECSCUSR sets.
        Standard = "standard",
        /// A block with round corners. It fills its cell.
        RoundedBlock = "rounded-block",
        /// A circle in the middle of its cell. It is as wide as the cell.
        Circle = "circle",
    }
}

word_setting! {
    /// How thick the line of an underline or of a bar is. It has no effect on
    /// each other shape.
    Size {
        /// A thin line.
        Thin = "thin",
        /// Half of the cell: its lower half for an underline, and its left half for
        /// a bar.
        Half = "half",
        /// The full cell.
        Full = "full",
    }
}

word_setting! {
    /// Which part of its shape the cursor paints.
    Fill {
        /// All of the shape.
        Filled = "filled",
        /// Only a line along the edge of the shape.
        Outline = "outline",
    }
}

word_setting! {
    /// What the cursor puts around its shape.
    Effect {
        /// Nothing.
        None = "none",
        /// A light in the color of the cursor.
        Glow = "glow",
        /// A black shadow to the right of the cursor and below it.
        Shadow = "shadow",
    }
}

word_setting! {
    /// How a blinking cursor changes between on and off. It has no effect on a
    /// steady cursor.
    BlinkStyle {
        /// The cursor is on for the first half of each blink, and then it is off.
        Hard = "hard",
        /// The cursor fades out in the first half of each blink, and then it fades
        /// in.
        Smooth = "smooth",
    }
}

word_setting! {
    /// How the cursor moves in its cell.
    Animation {
        /// It does not move.
        None = "none",
        /// The size changes around the center of the cell.
        Pulse = "pulse",
        /// The cursor is smaller, and it moves up and down.
        Bounce = "bounce",
    }
}

/// Defines a setting whose value is a decimal number between two limits.
macro_rules! decimal_setting {
    (
        $(#[$doc:meta])*
        $name:ident, from $min:literal to $max:literal, default $default:literal
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct $name(f64);

        /// A value is never NaN, because `new` refuses it. Thus each value is equal
        /// to itself.
        impl Eq for $name {}

        impl $name {
            /// The lowest value.
            pub const MIN: f64 = $min;
            /// The highest value.
            pub const MAX: f64 = $max;
            const VALUES: Values = Values::Number {
                min: Self::MIN,
                max: Self::MAX,
                default: $default,
            };

            /// The setting with this value, or `None` when the value is not from
            /// `MIN` to `MAX`.
            pub fn new(value: f64) -> Option<Self> {
                // The sum changes only -0.0, which no reader can read, to 0.0.
                (Self::MIN..=Self::MAX)
                    .contains(&value)
                    .then_some(Self(value + 0.0))
            }

            /// The value.
            pub fn get(self) -> f64 {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self($default)
            }
        }

        impl fmt::Display for $name {
            /// Writes the value as a decimal number, which each reader of the
            /// sequence can read back with no loss.
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = String;

            fn from_str(text: &str) -> Result<Self, String> {
                read_decimal(text).and_then(Self::new).ok_or_else(|| {
                    format!(
                        "\"{text}\" is not a decimal number from {} to {}",
                        Self::MIN,
                        Self::MAX
                    )
                })
            }
        }
    };
}

decimal_setting! {
    /// How often a blinking cursor blinks: the number of blinks in each second. The
    /// rate has no effect on a steady cursor. The default is the rate of xterm.js.
    BlinkRate, from 0.1 to 10.0, default 1.0
}

decimal_setting! {
    /// How much the cursor hides what is below it, together with its effect. A
    /// cursor with an opacity of 0 does not show.
    Opacity, from 0.0 to 1.0, default 1.0
}

/// Defines the settings: the field of [`CursorSettings`], the type of its value,
/// and its name in the sequence. This table is the one list of the settings, thus a
/// new setting is one more line of it.
macro_rules! settings {
    ($($(#[$doc:meta])* $field:ident: $kind:ident, $name:expr;)+) => {
        /// The value of each cursor setting. The default is that of a new terminal.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub struct CursorSettings {
            $($(#[$doc])* pub $field: $kind,)+
        }

        /// The rule of each setting, in the order of the fields of a sequence.
        pub const RULES: &[Rule] = &[
            $(Rule { name: $name, values: $kind::VALUES },)+
        ];

        /// One cursor setting with its value.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Setting {
            $($(#[$doc])* $kind($kind),)+
        }

        impl Setting {
            /// The name of the field of the sequence that holds this setting.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$kind(_) => $name,)+
                }
            }

            /// The setting of the field `name=value`, or `None` when no setting has
            /// this name or the setting does not have this value.
            fn read(name: &str, value: &str) -> Option<Self> {
                $(if name == $name {
                    return value.parse().ok().map(Self::$kind);
                })+
                None
            }

            /// The field of the sequence that holds this setting.
            fn field(self) -> String {
                match self {
                    $(Self::$kind(value) => format!("{}={value}", $name),)+
                }
            }
        }

        impl CursorSettings {
            /// Each setting, in the order of the fields of a sequence.
            fn all(self) -> impl Iterator<Item = Setting> {
                [$(Setting::$kind(self.$field),)+].into_iter()
            }

            /// Changes one setting. Each other one stays.
            pub fn set(&mut self, setting: Setting) {
                match setting {
                    $(Setting::$kind(value) => self.$field = value,)+
                }
            }

            /// The value that these settings have for the setting of `setting`.
            pub fn counterpart(self, setting: Setting) -> Setting {
                match setting {
                    $(Setting::$kind(_) => Setting::$kind(self.$field),)+
                }
            }
        }
    };
}

settings! {
    /// The shape, when it is not a shape of DECSCUSR.
    shape: CustomShape, "shape";
    /// How thick an underline or a bar is.
    size: Size, "size";
    /// Which part of the shape the cursor paints.
    fill: Fill, "fill";
    /// How much the cursor hides what is below it.
    opacity: Opacity, "opacity";
    /// What the cursor puts around its shape.
    effect: Effect, "effect";
    /// How often the cursor blinks.
    blink_rate: BlinkRate, BLINK_RATE;
    /// How the cursor changes between on and off.
    blink_style: BlinkStyle, "blink-style";
    /// How the cursor moves in its cell.
    animation: Animation, "animation";
}

impl CursorSettings {
    /// The sequence that brings a terminal with the default settings to these
    /// settings. It is empty when each setting is the default.
    pub fn sequence(self) -> String {
        let changed: Vec<Setting> = self
            .all()
            .filter(|setting| Self::default().counterpart(*setting) != *setting)
            .collect();
        sequence(&changed)
    }
}

/// The sequence that sets `settings`, and no other setting. It is empty when
/// `settings` is empty.
pub fn sequence(settings: &[Setting]) -> String {
    let fields: Vec<String> = settings.iter().map(|setting| setting.field()).collect();
    sequence_of(&fields, ST)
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
            if let Some(setting) = Setting::read(name, value) {
                settings.set(setting);
            }
        }
    }

    /// The sequence of this change without the fields that have one of `names`,
    /// with `terminator` at its end. It is `None` when the change has no such
    /// field, and it is empty when the change has no other field. An empty field
    /// does not stay, because alone it is the text of the reset.
    pub fn without(&self, names: &[&str], terminator: &str) -> Option<String> {
        let Self::Set(fields) = self else {
            return None;
        };
        let has_name = |field: &str| {
            field
                .split_once('=')
                .is_some_and(|(name, _)| names.contains(&name))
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
