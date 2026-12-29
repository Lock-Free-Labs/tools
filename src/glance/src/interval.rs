//! The time between two samples.
//!
//! A person gives the interval in seconds on the command line. This module
//! turns that text into a duration and refuses a value that the tool cannot
//! use.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

/// The default interval, in seconds.
const DEFAULT_SECONDS: u64 = 1;

/// The time between two samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval(Duration);

impl Interval {
    /// The default interval of 1 second.
    pub const DEFAULT: Interval = Interval(Duration::from_secs(DEFAULT_SECONDS));

    /// The smallest interval. A shorter interval costs more CPU time than it shows.
    pub const MINIMUM: Duration = Duration::from_millis(250);

    /// The interval as a duration.
    #[must_use]
    pub fn duration(self) -> Duration {
        self.0
    }

    /// The interval in seconds.
    #[must_use]
    pub fn seconds(self) -> f64 {
        self.0.as_secs_f64()
    }
}

impl fmt::Display for Interval {
    /// Writes the interval as a plain number of seconds. The text parses back
    /// through `FromStr` to the same interval, and clap needs this to show and
    /// to read the default value.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.seconds())
    }
}

/// The reason that a text is not an interval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalError(durations::ParseError);

impl fmt::Display for IntervalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the interval is not correct: {}", self.0)
    }
}

impl std::error::Error for IntervalError {}

impl FromStr for Interval {
    type Err = IntervalError;

    /// Reads the interval from a decimal number of seconds.
    ///
    /// # Errors
    ///
    /// Returns an error if the text is not a number, is below
    /// `Interval::MINIMUM`, or is too large for a duration.
    fn from_str(text: &str) -> Result<Interval, IntervalError> {
        durations::parse_seconds(text, Interval::MINIMUM)
            .map(Interval)
            .map_err(IntervalError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Interval, IntervalError> {
        text.parse::<Interval>()
    }

    #[test]
    fn one_is_one_second() {
        assert_eq!(parse("1").unwrap().duration(), Duration::from_secs(1));
    }

    #[test]
    fn the_minimum_is_accepted() {
        assert_eq!(
            parse("0.25").unwrap().duration(),
            Duration::from_millis(250)
        );
    }

    #[test]
    fn a_decimal_number_is_accepted() {
        let interval = parse("2.5").unwrap();
        assert_eq!(interval.duration(), Duration::from_millis(2500));
        assert!((interval.seconds() - 2.5).abs() < 1e-12);
    }

    #[test]
    fn a_text_that_is_not_an_interval_is_refused() {
        for text in ["0.24", "0", "-1", "abc", "", "NaN", "inf", "1e300"] {
            assert!(parse(text).is_err(), "{text:?} must be refused");
        }
    }

    #[test]
    fn the_default_is_one_second() {
        assert_eq!(Interval::DEFAULT.duration(), Duration::from_secs(1));
    }

    #[test]
    fn the_text_of_an_interval_parses_back_to_the_same_interval() {
        for text in ["0.25", "1", "2.5"] {
            let interval = parse(text).unwrap();
            assert_eq!(parse(&interval.to_string()).unwrap(), interval, "{text}");
        }
        assert_eq!(
            parse(&Interval::DEFAULT.to_string()).unwrap(),
            Interval::DEFAULT
        );
        assert_eq!(Interval::DEFAULT.to_string(), "1");
    }

    /// clap names the flag before this message, thus the message gives only the
    /// fault and the accepted form.
    #[test]
    fn the_message_of_a_refusal_is_the_message_of_the_parser() {
        assert_eq!(
            parse("0.1").unwrap_err().to_string(),
            "`0.1` is below the minimum of 0.25 seconds: write a number of seconds, as in `2` or `2.5`"
        );
    }
}
