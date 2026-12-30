//! A duration as text: the text of a flag or of a setting, the same text back, and
//! the elapsed time that a person reads.
//!
//! Eight tools of this workspace read a duration from text, and each one had its
//! own parser. The parsers did not accept the same units, and their messages did
//! not agree. Four tools wrote an elapsed time in its two largest units, and two of
//! them did not pad the second unit. This crate holds the two grammars and the two
//! writers.
//!
//! ```
//! use std::time::Duration;
//!
//! let window = durations::parse("90m").unwrap();
//! assert_eq!(window, Duration::from_mins(90));
//! assert_eq!(durations::write(window), "90m");
//! assert_eq!(durations::elapsed(window), "1h 30m");
//! ```
//!
//! # The two grammars
//!
//! - [`parse`] reads a whole number above 0 and one unit: `ms`, `s`, `m`, `h`, or
//!   `d`. [`write()`] gives that form back.
//! - [`parse_seconds`] reads a decimal number of seconds, and the caller gives the
//!   minimum.
//!
//! In each grammar, spaces around the text do not count. No input causes a panic.
//!
//! # The two writers
//!
//! - [`write()`] is for a duration that a person chose, such as a window or an
//!   interval. The text is exact to 1 ms.
//! - [`elapsed`] is for a time that the tool measured, such as an age. The text is
//!   short, and it is never wider than 7 columns.
//!
//! # What stays with the caller
//!
//! A maximum, a minimum for [`parse`], a default, and the name of the flag or of
//! the setting. A tool that has an error type wraps [`ParseError`] in it. But a
//! tool that accepts different forms builds its message from
//! [`ParseError::fault`]. `repo_guards::duration_wall` refuses a second parser and
//! a second writer in this workspace.

use std::fmt;
use std::time::Duration;

/// The reason why a text is not a duration.
///
/// The message names the text, the fault, and the forms that the parser accepts.
/// It has no full stop, thus a caller can put it into a longer sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The text without the spaces around it.
    text: String,
    /// What is wrong with the text.
    fault: Fault,
    /// What a person writes in place of the text.
    accepted: &'static str,
}

impl ParseError {
    /// What is wrong with the text.
    #[must_use]
    pub fn fault(&self) -> Fault {
        self.fault
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            text,
            fault,
            accepted,
        } = self;
        if text.is_empty() {
            write!(f, "the duration {fault}: {accepted}")
        } else {
            write!(f, "`{text}` {fault}: {accepted}")
        }
    }
}

impl std::error::Error for ParseError {}

/// What is wrong with a text that is not a duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The text holds nothing but spaces.
    Empty,
    /// A `-` or a `+` comes before the number.
    Sign,
    /// No digit comes before the unit.
    NoNumber,
    /// The number has a decimal part, and the grammar takes a whole number.
    Decimal,
    /// No unit comes after the number.
    NoUnit,
    /// The text after the number is not one of the units.
    UnknownUnit,
    /// The number is 0.
    Zero,
    /// A [`Duration`] cannot hold the value.
    TooLarge,
    /// The text is not a number of seconds.
    NotANumber,
    /// The number of seconds is below the minimum of the caller.
    TooSmall {
        /// The minimum of the caller.
        min: Duration,
    },
}

impl fmt::Display for Fault {
    /// Writes the fault as the words after the text, for example `has no unit`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "is empty",
            Self::Sign => "has a sign",
            Self::NoNumber => "has no number",
            Self::Decimal => "is a decimal number",
            Self::NoUnit => "has no unit",
            Self::UnknownUnit => "has an unknown unit",
            Self::Zero => "is zero",
            Self::TooLarge => "is too large",
            Self::NotANumber => "is not a number",
            Self::TooSmall { min } => {
                return write!(f, "is below the minimum of {} seconds", min.as_secs_f64());
            }
        })
    }
}

/// The milliseconds in one second.
const MILLIS_PER_SECOND: u128 = 1_000;

/// The smallest unit, and its length in milliseconds.
const MILLISECOND: (&str, u128) = ("ms", 1);

/// Each unit and its length in milliseconds, largest first. [`write()`] takes the
/// first unit that divides a duration.
const UNITS: [(&str, u128); 5] = [
    ("d", 86_400 * MILLIS_PER_SECOND),
    ("h", 3_600 * MILLIS_PER_SECOND),
    ("m", 60 * MILLIS_PER_SECOND),
    ("s", MILLIS_PER_SECOND),
    MILLISECOND,
];

/// What a person writes for [`parse`].
const UNIT_FORM: &str = "write a whole number above 0 and then `ms`, `s`, `m`, `h`, or `d`, \
                         as in `1500ms`, `15m`, or `2d`";

/// Reads a whole number above 0 and one unit: `ms`, `s`, `m`, `h` or `d`.
///
/// Spaces around the text do not count. A space between the number and the unit
/// is an error.
///
/// # Errors
///
/// Returns a [`ParseError`] for an empty text, a sign, a missing number, a decimal
/// number, a missing or unknown unit, 0, and a value too large for a [`Duration`].
pub fn parse(text: &str) -> Result<Duration, ParseError> {
    let text = text.trim();
    read_unit_form(text).map_err(|fault| ParseError {
        text: text.to_owned(),
        fault,
        accepted: UNIT_FORM,
    })
}

/// Reads `text`, which has no spaces around it, for [`parse`].
fn read_unit_form(text: &str) -> Result<Duration, Fault> {
    if text.is_empty() {
        return Err(Fault::Empty);
    }
    if text.starts_with(['-', '+']) {
        return Err(Fault::Sign);
    }
    let unit = text.trim_start_matches(|character: char| character.is_ascii_digit());
    let number = text.strip_suffix(unit).unwrap_or_default();
    let decimal_part = unit.strip_prefix('.').unwrap_or_default();
    if decimal_part.starts_with(|character: char| character.is_ascii_digit()) {
        return Err(Fault::Decimal);
    }
    if number.is_empty() {
        return Err(Fault::NoNumber);
    }
    if unit.is_empty() {
        return Err(Fault::NoUnit);
    }
    let (_, millis_per_unit) = UNITS
        .into_iter()
        .find(|(name, _)| *name == unit)
        .ok_or(Fault::UnknownUnit)?;
    // The number holds only digits, thus the parse fails only for a value that
    // does not fit.
    let count: u128 = number.parse().map_err(|_| Fault::TooLarge)?;
    if count == 0 {
        return Err(Fault::Zero);
    }
    count
        .checked_mul(millis_per_unit)
        .and_then(from_millis)
        .ok_or(Fault::TooLarge)
}

/// The duration of `millis` milliseconds, or `None` when a [`Duration`] cannot
/// hold it.
///
/// `Duration::from_millis` takes a `u64`, thus it cannot give each duration that
/// [`write()`] gets.
fn from_millis(millis: u128) -> Option<Duration> {
    let seconds = u64::try_from(millis / MILLIS_PER_SECOND).ok()?;
    let rest = u64::try_from(millis % MILLIS_PER_SECOND).ok()?;
    Duration::from_secs(seconds).checked_add(Duration::from_millis(rest))
}

/// What a person writes for [`parse_seconds`].
const SECONDS_FORM: &str = "write a number of seconds, as in `2` or `2.5`";

/// Reads a decimal number of seconds, at least `min`.
///
/// Spaces around the text do not count. The parser rounds the number to the
/// nearest nanosecond, and then compares it with `min`.
///
/// # Errors
///
/// Returns a [`ParseError`] for an empty text, a text that is not a number, a
/// number below `min`, and a number too large for a [`Duration`].
pub fn parse_seconds(text: &str, min: Duration) -> Result<Duration, ParseError> {
    let text = text.trim();
    read_seconds(text, min).map_err(|fault| ParseError {
        text: text.to_owned(),
        fault,
        accepted: SECONDS_FORM,
    })
}

/// Reads `text`, which has no spaces around it, for [`parse_seconds`].
fn read_seconds(text: &str, min: Duration) -> Result<Duration, Fault> {
    if text.is_empty() {
        return Err(Fault::Empty);
    }
    let seconds: f64 = text.parse().map_err(|_| Fault::NotANumber)?;
    if seconds.is_nan() {
        return Err(Fault::NotANumber);
    }
    if seconds < 0.0 {
        return Err(Fault::TooSmall { min });
    }
    // The number is 0 or more, thus the conversion fails only for a value that
    // does not fit. Infinity is such a value.
    let duration = Duration::try_from_secs_f64(seconds).map_err(|_| Fault::TooLarge)?;
    if duration < min {
        return Err(Fault::TooSmall { min });
    }
    Ok(duration)
}

/// Writes the largest unit that divides the duration exactly: `2d`, `8h`, `90m`,
/// `45s`, `500ms`.
///
/// [`parse`] reads the result back. 0 gives `0s`, which [`parse`] refuses. A part
/// below 1 ms is lost.
#[must_use]
pub fn write(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis == 0 {
        return "0s".to_owned();
    }
    let (name, millis_per_unit) = UNITS
        .into_iter()
        .find(|(_, millis_per_unit)| millis.is_multiple_of(*millis_per_unit))
        .unwrap_or(MILLISECOND);
    format!("{}{name}", millis / millis_per_unit)
}

/// The seconds in one minute.
const MINUTE: u64 = 60;

/// The seconds in one hour.
const HOUR: u64 = 60 * MINUTE;

/// The seconds in one day.
const DAY: u64 = 24 * HOUR;

/// The first duration that [`elapsed`] does not count, in seconds. A count of
/// three digits makes the text wider than 7 columns.
const HUNDRED_DAYS: u64 = 100 * DAY;

/// Writes the two largest units of the duration, the second one with two digits:
/// `45s`, `12m 03s`, `2h 14m`, `3d 04h`. From 100 days, the text is `>99d`.
///
/// The text is never wider than 7 columns, thus a column of times has a fixed
/// width. A part below 1 second is lost. [`parse`] refuses `0s`, `>99d`, and each
/// text of two units.
#[must_use]
pub fn elapsed(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds < MINUTE {
        format!("{seconds}s")
    } else if seconds < HOUR {
        format!("{}m {:02}s", seconds / MINUTE, seconds % MINUTE)
    } else if seconds < DAY {
        format!("{}h {:02}m", seconds / HOUR, seconds % HOUR / MINUTE)
    } else if seconds < HUNDRED_DAYS {
        format!("{}d {:02}h", seconds / DAY, seconds % DAY / HOUR)
    } else {
        ">99d".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The largest number of days that a `Duration` holds.
    const MOST_DAYS: u64 = u64::MAX / DAY;

    /// The fault of a text that [`parse`] refuses.
    fn fault(text: &str) -> Fault {
        parse(text).expect_err(text).fault()
    }

    /// The fault of a text that [`parse_seconds`] refuses for a minimum of 0.25 s.
    fn seconds_fault(text: &str) -> Fault {
        parse_seconds(text, MIN).expect_err(text).fault()
    }

    /// The minimum that the tests of [`parse_seconds`] give.
    const MIN: Duration = Duration::from_millis(250);

    #[test]
    fn parse_reads_a_whole_number_and_each_unit() {
        let cases = [
            ("500ms", Duration::from_millis(500)),
            ("1500ms", Duration::from_millis(1_500)),
            ("1s", Duration::from_secs(1)),
            ("90s", Duration::from_secs(90)),
            ("15m", Duration::from_mins(15)),
            ("05m", Duration::from_mins(5)),
            ("8h", Duration::from_hours(8)),
            ("2d", Duration::from_secs(2 * DAY)),
        ];
        for (text, expected) in cases {
            assert_eq!(parse(text), Ok(expected), "{text}");
        }
    }

    #[test]
    fn parse_does_not_count_the_spaces_around_the_text() {
        assert_eq!(parse("  8h\t\n"), Ok(Duration::from_hours(8)));
    }

    #[test]
    fn parse_refuses_a_text_that_is_not_a_duration_and_names_the_fault() {
        let cases = [
            ("", Fault::Empty),
            (" \t", Fault::Empty),
            ("-1s", Fault::Sign),
            ("+5s", Fault::Sign),
            ("-", Fault::Sign),
            ("s", Fault::NoNumber),
            ("ms", Fault::NoNumber),
            ("abc", Fault::NoNumber),
            ("1.5h", Fault::Decimal),
            (".5s", Fault::Decimal),
            ("0.5", Fault::Decimal),
            ("10", Fault::NoUnit),
            ("0", Fault::NoUnit),
            ("10x", Fault::UnknownUnit),
            ("1sec", Fault::UnknownUnit),
            ("5S", Fault::UnknownUnit),
            ("5M", Fault::UnknownUnit),
            ("8 h", Fault::UnknownUnit),
            ("5.s", Fault::UnknownUnit),
            ("5s5", Fault::UnknownUnit),
            ("1h30m", Fault::UnknownUnit),
            ("1e3s", Fault::UnknownUnit),
        ];
        for (text, expected) in cases {
            assert_eq!(fault(text), expected, "{text:?}");
        }
    }

    /// A split of the text between two bytes of one character causes a panic.
    #[test]
    fn parse_refuses_a_text_with_multi_byte_characters() {
        for text in ["1秒", "1🎉", "1é", "5日5"] {
            assert_eq!(fault(text), Fault::UnknownUnit, "{text}");
        }
        for text in ["秒", "café", "½s", "五s", "٥s", "日本語h"] {
            assert_eq!(fault(text), Fault::NoNumber, "{text}");
        }
    }

    #[test]
    fn parse_refuses_0_in_each_unit() {
        for text in ["0ms", "0s", "0m", "0h", "0d", "000s"] {
            assert_eq!(fault(text), Fault::Zero, "{text}");
        }
    }

    #[test]
    fn parse_reads_the_largest_value_of_each_unit_and_refuses_the_next_one() {
        let last_milli = u128::from(u64::MAX) * 1_000 + 999;
        let cases = [
            ("ms", last_milli),
            ("s", u128::from(u64::MAX)),
            ("m", u128::from(u64::MAX / 60)),
            ("h", u128::from(u64::MAX / 3_600)),
            ("d", u128::from(MOST_DAYS)),
        ];
        for (unit, largest) in cases {
            let text = format!("{largest}{unit}");
            assert!(parse(&text).is_ok(), "{text}");
            let text = format!("{}{unit}", largest + 1);
            assert_eq!(fault(&text), Fault::TooLarge, "{text}");
        }
    }

    /// The first number does not fit in the arithmetic before the
    /// multiplication, and the second one does not fit after it.
    #[test]
    fn parse_refuses_a_number_that_its_arithmetic_cannot_hold() {
        for text in [format!("{}0ms", u128::MAX), format!("{}d", u128::MAX)] {
            assert_eq!(fault(&text), Fault::TooLarge, "{text}");
        }
    }

    #[test]
    fn each_message_of_parse_names_the_text_the_fault_and_the_accepted_forms() {
        let cases = [
            ("-1s", "has a sign"),
            ("ms", "has no number"),
            ("1.5h", "is a decimal number"),
            ("10", "has no unit"),
            ("10x", "has an unknown unit"),
            ("0s", "is zero"),
            ("213503982334602d", "is too large"),
        ];
        for (text, fault) in cases {
            assert_eq!(
                parse(text).expect_err(text).to_string(),
                format!(
                    "`{text}` {fault}: write a whole number above 0 and then `ms`, `s`, `m`, \
                     `h`, or `d`, as in `1500ms`, `15m`, or `2d`"
                ),
            );
        }
    }

    #[test]
    fn a_message_gives_the_text_without_the_spaces_around_it() {
        let message = parse(" 10x ").expect_err("an unknown unit").to_string();
        assert!(message.starts_with("`10x` "), "{message}");
    }

    #[test]
    fn the_message_of_an_empty_text_quotes_no_text() {
        let cases = [
            (parse("  "), "write a whole number above 0"),
            (parse_seconds("", MIN), "write a number of seconds"),
        ];
        for (result, accepted) in cases {
            let message = result.expect_err("an empty text").to_string();
            assert!(
                message.starts_with(&format!("the duration is empty: {accepted}")),
                "{message}"
            );
        }
    }

    #[test]
    fn write_takes_the_largest_unit_that_divides_the_duration() {
        let cases = [
            (Duration::from_millis(500), "500ms"),
            (Duration::from_millis(1_500), "1500ms"),
            (Duration::from_millis(60_001), "60001ms"),
            (Duration::from_secs(1), "1s"),
            (Duration::from_secs(90), "90s"),
            (Duration::from_secs(900), "15m"),
            (Duration::from_secs(5_400), "90m"),
            (Duration::from_secs(3_600), "1h"),
            (Duration::from_hours(36), "36h"),
            (Duration::from_hours(24), "1d"),
            (Duration::from_hours(48), "2d"),
            (Duration::from_secs(DAY + 1), "86401s"),
        ];
        for (duration, expected) in cases {
            assert_eq!(write(duration), expected);
        }
    }

    #[test]
    fn write_gives_0s_for_0() {
        assert_eq!(write(Duration::ZERO), "0s");
    }

    #[test]
    fn write_drops_the_part_below_1_ms() {
        assert_eq!(write(Duration::from_nanos(999_999)), "0s");
        assert_eq!(write(Duration::from_nanos(1_000_999_999)), "1s");
        assert_eq!(write(Duration::from_nanos(1_500_000)), "1ms");
    }

    #[test]
    fn parse_reads_each_text_of_write_back() {
        let durations = [
            Duration::from_millis(1),
            Duration::from_millis(500),
            Duration::from_millis(1_500),
            Duration::from_secs(45),
            Duration::from_mins(90),
            Duration::from_hours(8),
            Duration::from_secs(2 * DAY),
            Duration::from_secs(u64::MAX),
            Duration::from_secs(MOST_DAYS * DAY),
            Duration::new(u64::MAX, 999_000_000),
        ];
        for duration in durations {
            let text = write(duration);
            assert_eq!(parse(&text), Ok(duration), "{text}");
        }
    }

    #[test]
    fn write_gives_the_text_of_parse_back_in_each_unit() {
        for text in ["500ms", "45s", "90m", "8h", "2d"] {
            assert_eq!(parse(text).map(write).as_deref(), Ok(text));
        }
    }

    /// Each edge of [`elapsed`] in seconds, and its text.
    const ELAPSED_CASES: [(u64, &str); 17] = [
        (0, "0s"),
        (45, "45s"),
        (59, "59s"),
        (60, "1m 00s"),
        (723, "12m 03s"),
        (3_599, "59m 59s"),
        (3_600, "1h 00m"),
        (3_930, "1h 05m"),
        (8_040, "2h 14m"),
        (86_399, "23h 59m"),
        (86_400, "1d 00h"),
        (3 * DAY + 4 * HOUR, "3d 04h"),
        (99 * DAY, "99d 00h"),
        (100 * DAY - 1, "99d 23h"),
        (100 * DAY, ">99d"),
        (1_000 * DAY, ">99d"),
        (u64::MAX, ">99d"),
    ];

    #[test]
    fn elapsed_writes_the_two_largest_units_and_a_cap() {
        for (seconds, expected) in ELAPSED_CASES {
            assert_eq!(
                elapsed(Duration::from_secs(seconds)),
                expected,
                "{seconds} s"
            );
        }
    }

    #[test]
    fn elapsed_drops_the_part_below_1_second() {
        assert_eq!(elapsed(Duration::from_millis(999)), "0s");
        assert_eq!(elapsed(Duration::new(59, 999_999_999)), "59s");
        assert_eq!(elapsed(Duration::MAX), ">99d");
    }

    /// The text is ASCII, thus one byte is one column.
    #[test]
    fn elapsed_is_never_wider_than_7_columns() {
        let edges = ELAPSED_CASES.map(|(seconds, _)| seconds);
        for seconds in edges.into_iter().chain((0..200 * DAY).step_by(997)) {
            let text = elapsed(Duration::from_secs(seconds));
            assert!(text.is_ascii(), "{seconds} s gave {text:?}");
            assert!(
                (2..=7).contains(&text.len()),
                "{seconds} s gave {text:?}, which has {} columns",
                text.len()
            );
        }
    }

    #[test]
    fn parse_seconds_reads_a_whole_and_a_decimal_number() {
        let cases = [
            ("1", Duration::from_secs(1)),
            ("2.5", Duration::from_millis(2_500)),
            ("0.5", Duration::from_millis(500)),
            (".5", Duration::from_millis(500)),
            (" 2 \n", Duration::from_secs(2)),
        ];
        for (text, expected) in cases {
            assert_eq!(parse_seconds(text, MIN), Ok(expected), "{text:?}");
        }
    }

    /// `0.1` has no exact form in binary, thus a comparison of two `f64` values
    /// can refuse the minimum itself.
    #[test]
    fn parse_seconds_accepts_the_minimum_itself() {
        for (text, millis) in [("0.25", 250), ("0.1", 100), ("0.3", 300), ("0", 0)] {
            let min = Duration::from_millis(millis);
            assert_eq!(parse_seconds(text, min), Ok(min), "{text}");
        }
    }

    #[test]
    fn parse_seconds_refuses_a_number_below_the_minimum() {
        for text in ["0.24", "0.1", "0", "-0", "-1", "-1e300", "-inf"] {
            assert_eq!(seconds_fault(text), Fault::TooSmall { min: MIN }, "{text}");
        }
    }

    /// A time limit that must be above 0 has a minimum of 1 ns.
    #[test]
    fn parse_seconds_refuses_what_rounds_to_0_when_the_minimum_is_1_ns() {
        let min = Duration::from_nanos(1);
        for text in ["0", "0.0000000001", "-0.0000000001"] {
            assert_eq!(
                parse_seconds(text, min).expect_err(text).fault(),
                Fault::TooSmall { min },
                "{text}"
            );
        }
        assert_eq!(parse_seconds("0.000000001", min), Ok(min));
    }

    #[test]
    fn parse_seconds_refuses_a_negative_number_when_the_minimum_is_0() {
        let min = Duration::ZERO;
        assert_eq!(
            parse_seconds("-1", min).expect_err("a negative").fault(),
            Fault::TooSmall { min }
        );
    }

    #[test]
    fn parse_seconds_refuses_a_number_too_large_for_a_duration() {
        for text in ["1e300", "1e999", "inf", "18446744073709551616"] {
            assert_eq!(seconds_fault(text), Fault::TooLarge, "{text}");
        }
    }

    #[test]
    fn parse_seconds_refuses_a_text_that_is_not_a_number() {
        for text in ["abc", "NaN", "5s", "1,5", "1 2", "日本語", "٥"] {
            assert_eq!(seconds_fault(text), Fault::NotANumber, "{text}");
        }
        assert_eq!(seconds_fault(" "), Fault::Empty);
    }

    #[test]
    fn each_message_of_parse_seconds_names_the_text_the_fault_and_the_accepted_forms() {
        let cases = [
            ("abc", "is not a number"),
            ("0.1", "is below the minimum of 0.25 seconds"),
            ("1e300", "is too large"),
        ];
        for (text, fault) in cases {
            assert_eq!(
                parse_seconds(text, MIN).expect_err(text).to_string(),
                format!("`{text}` {fault}: write a number of seconds, as in `2` or `2.5`"),
            );
        }
    }
}
