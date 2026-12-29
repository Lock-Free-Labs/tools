//! A length of time on the command line: `5s`, `10m`, `2h`, `7d`, or a bare
//! `5`, which is 5 seconds.
//!
//! Each flag of `faulte` that takes a time takes a [`Span`]. No such flag means
//! anything at zero: a sample of no time measures nothing, and a session idle
//! for no time is a session in use. Thus the parser refuses zero for every
//! flag, and a caller never checks for it.
//!
//! The crate `durations` reads the text and writes it back. A [`Span`] adds two
//! rules: a bare number is a number of seconds, and a part of a second is an
//! error, because `top -s` takes whole seconds. Thus [`Span`] prints back
//! exactly, and `faulte` can print a command line that gives the same values
//! again.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use durations::Fault;

/// A length of time that a person gave on the command line: a whole number of
/// seconds, 1 or more.
///
/// Parse it with [`str::parse`]. Print it with [`fmt::Display`], which gives the
/// shortest text that parses back to the same value. Convert it to a
/// [`Duration`] with [`From`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span(Duration);

/// What a person writes for a [`Span`], as a refusal tells it.
const FORMS: &str = "write a whole number above 0, alone for seconds or with `s`, `m`, `h`, \
                     or `d`, as in `5`, `10m`, or `7d`";

/// The reason why a text is not a [`Span`].
///
/// The message gives the text of the person, the fault, and the forms that a
/// [`Span`] takes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseSpanError {
    /// The text is not a duration.
    #[error("{} {fault}: {FORMS}", named(.text))]
    NotADuration {
        /// The text without the spaces around it.
        text: String,
        /// What is wrong with the text.
        fault: Fault,
    },
    /// The duration holds a part of a second.
    #[error("`{text}` holds a part of a second: {FORMS}")]
    PartOfASecond {
        /// The text without the spaces around it.
        text: String,
    },
}

/// The words of a message that stand for `text`.
fn named(text: &str) -> String {
    if text.is_empty() {
        "the duration".to_owned()
    } else {
        format!("`{text}`")
    }
}

impl FromStr for Span {
    type Err = ParseSpanError;

    /// Parses the form of [`durations::parse`], or a bare number of seconds.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        let duration = match durations::parse(text) {
            Err(error) if error.fault() == Fault::NoUnit => durations::parse(&format!("{text}s")),
            read => read,
        }
        .map_err(|error| ParseSpanError::NotADuration {
            text: text.to_owned(),
            fault: error.fault(),
        })?;
        if duration.subsec_nanos() != 0 {
            return Err(ParseSpanError::PartOfASecond {
                text: text.to_owned(),
            });
        }
        Ok(Self(duration))
    }
}

impl fmt::Display for Span {
    /// Writes the span in the largest unit that divides it exactly, for
    /// example `7d` for 604,800 seconds and `90s` for 90 seconds. The text always
    /// parses back to the same span.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&durations::write(self.0))
    }
}

impl From<Span> for Duration {
    fn from(span: Span) -> Self {
        span.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses `text` and gives the number of seconds, or the error.
    fn seconds(text: &str) -> Result<u64, ParseSpanError> {
        text.parse::<Span>()
            .map(|span| Duration::from(span).as_secs())
    }

    #[test]
    fn a_whole_number_with_a_unit_parses_to_its_seconds() {
        let cases = [
            ("5s", 5),
            ("10m", 600),
            ("2h", 7_200),
            ("7d", 604_800),
            ("5", 5),
            ("90", 90),
            ("05m", 300),
        ];
        for (text, expected) in cases {
            assert_eq!(seconds(text), Ok(expected), "the text {text:?}");
        }
    }

    /// The fault of `text`, which is not a duration.
    fn fault(text: &str) -> Fault {
        match seconds(text) {
            Err(ParseSpanError::NotADuration { fault, .. }) => fault,
            other => panic!("{text:?} is not a duration, but it gives {other:?}"),
        }
    }

    #[test]
    fn a_text_that_is_not_a_duration_is_refused() {
        let cases = [
            ("", Fault::Empty),
            ("-5", Fault::Sign),
            ("1.5h", Fault::Decimal),
            ("0.5", Fault::Decimal),
            ("s", Fault::NoNumber),
            ("5x", Fault::UnknownUnit),
            ("5日", Fault::UnknownUnit),
        ];
        for (text, expected) in cases {
            assert_eq!(fault(text), expected, "the text {text:?}");
        }
    }

    #[test]
    fn a_bare_number_obeys_the_limits_of_a_number_of_seconds() {
        assert_eq!(seconds("18446744073709551615"), Ok(u64::MAX));
        assert_eq!(fault("18446744073709551616"), Fault::TooLarge);
        assert_eq!(fault("0"), Fault::Zero);
        assert_eq!(fault("0s"), Fault::Zero);
    }

    /// The message of the refusal of `text`.
    fn refusal(text: &str) -> String {
        seconds(text)
            .expect_err("the text is not a span")
            .to_string()
    }

    #[test]
    fn a_refusal_gives_the_text_of_the_person_and_the_forms_of_a_span() {
        const EXPECTED_FORMS: &str = "write a whole number above 0, alone for seconds \
             or with `s`, `m`, `h`, or `d`, as in `5`, `10m`, or `7d`";
        let cases = [
            ("0", "`0` is zero"),
            (
                "18446744073709551616",
                "`18446744073709551616` is too large",
            ),
            ("5x", "`5x` has an unknown unit"),
            (" 5x ", "`5x` has an unknown unit"),
            ("", "the duration is empty"),
            ("500ms", "`500ms` holds a part of a second"),
        ];
        for (text, fact) in cases {
            assert_eq!(
                refusal(text),
                format!("{fact}: {EXPECTED_FORMS}"),
                "the text {text:?}"
            );
        }
    }

    #[test]
    fn each_example_of_a_refusal_is_a_span() {
        let message = refusal("5x");
        let (_, examples) = message
            .split_once("as in ")
            .expect("the message gives examples");
        // The texts between backticks are each second part of the split.
        let examples: Vec<&str> = examples.split('`').skip(1).step_by(2).collect();

        assert_eq!(examples.len(), 3, "{message}");
        for example in examples {
            assert!(
                example.parse::<Span>().is_ok(),
                "the example {example:?} of {message:?} is not a span"
            );
        }
    }

    #[test]
    fn a_number_of_milliseconds_is_a_span_when_it_makes_whole_seconds() {
        assert_eq!(seconds("2000ms"), Ok(2));

        for text in ["1500ms", "500ms"] {
            let refused = seconds(text);
            assert!(
                matches!(refused, Err(ParseSpanError::PartOfASecond { .. })),
                "{text:?} holds a part of a second, but it gives {refused:?}"
            );
        }
    }

    #[test]
    fn the_spaces_around_a_span_do_not_count() {
        assert_eq!(seconds(" 5s "), Ok(5));
        assert_eq!(seconds(" 5 "), Ok(5));
    }

    #[test]
    fn a_span_prints_in_the_largest_unit_that_divides_it_exactly() {
        let cases = [
            ("604800", "7d"),
            ("600", "10m"),
            ("90", "90s"),
            ("5", "5s"),
            ("3600", "1h"),
            ("5400", "90m"),
            ("86400", "1d"),
            ("90000", "25h"),
            ("86401", "86401s"),
            ("120s", "2m"),
            ("48h", "2d"),
            ("18446744073709551615", "18446744073709551615s"),
            ("213503982334601d", "213503982334601d"),
        ];
        for (text, expected) in cases {
            let span: Span = text.parse().expect("the text is a duration");
            let printed = span.to_string();

            assert_eq!(printed, expected, "the text {text:?}");
            assert_eq!(
                printed.parse::<Span>(),
                Ok(span),
                "the printed text {printed:?} parses back to the same span"
            );
        }
    }
}
