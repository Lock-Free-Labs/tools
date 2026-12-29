//! The text of each time that a person reads.
//!
//! A person reads a time in their own time zone and in the 12-hour format, for
//! example `3:45 PM`. Each tool of this workspace had its own format string,
//! and the strings did not agree: most of them gave the 24-hour format, and three
//! tools gave UTC. This crate holds the four formats once.
//!
//! # The caller gives the time zone
//!
//! Each function takes a time and the time zone of the reader. The time is an
//! instant, or RFC 3339 text for [`rfc3339_date_clock_seconds`]. A tool gives
//! [`chrono::Local`], and a test gives a fixed zone. The zone of the time itself
//! does not reach the result. Thus a time that arrives in UTC cannot print as UTC
//! by accident.
//!
//! # Columns
//!
//! The hour has no leading zero and no leading space, thus the width of a text
//! changes with the hour. A column of times pads each text on the right to the
//! matching width constant:
//!
//! ```
//! use chrono::{TimeZone, Utc};
//! use clocktext::{clock_seconds, CLOCK_SECONDS_WIDTH};
//!
//! let at = Utc.with_ymd_and_hms(2026, 12, 3, 13, 5, 9).unwrap();
//! let cell = format!("{:<CLOCK_SECONDS_WIDTH$}|", clock_seconds(&at, &Utc));
//! assert_eq!(cell, "1:05:09 PM |");
//! ```
//!
//! # What this crate is not for
//!
//! A time that a program reads keeps the format of that program: a file name, an
//! API parameter, a signature, or a log field. The `clippy.toml` of the workspace
//! bans the `format` methods of chrono, and such a call states its reason with an
//! `#[expect]`.

use std::fmt::Display;

use chrono::{DateTime, TimeZone};

/// The chrono format of [`clock`]. `%-I` is the hour of the 12-hour clock with no
/// padding.
const CLOCK_FORMAT: &str = "%-I:%M %p";

/// The chrono format of [`clock_seconds`].
const CLOCK_SECONDS_FORMAT: &str = "%-I:%M:%S %p";

/// The chrono format of [`date_clock`].
const DATE_CLOCK_FORMAT: &str = "%Y-%m-%d %-I:%M %p";

/// The chrono format of [`date_clock_seconds`].
const DATE_CLOCK_SECONDS_FORMAT: &str = "%Y-%m-%d %-I:%M:%S %p";

/// The columns of the longest text that [`clock`] gives, `12:45 PM`.
pub const CLOCK_WIDTH: usize = 8;

/// The columns of the longest text that [`clock_seconds`] gives, `12:45:12 PM`.
pub const CLOCK_SECONDS_WIDTH: usize = 11;

/// The columns of the longest text that [`date_clock`] gives for a year of four
/// digits, `2026-12-03 12:45 PM`.
pub const DATE_CLOCK_WIDTH: usize = 19;

/// The columns of the longest text that [`date_clock_seconds`] gives for a year
/// of four digits, `2026-12-03 12:45:12 PM`.
pub const DATE_CLOCK_SECONDS_WIDTH: usize = 22;

/// Gives the clock of `at` in `zone`, for example `3:45 PM`.
#[must_use]
pub fn clock<Tz>(at: &DateTime<impl TimeZone>, zone: &Tz) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    text(at, zone, CLOCK_FORMAT)
}

/// Gives the clock of `at` in `zone` with the seconds, for example `3:45:12 PM`.
#[must_use]
pub fn clock_seconds<Tz>(at: &DateTime<impl TimeZone>, zone: &Tz) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    text(at, zone, CLOCK_SECONDS_FORMAT)
}

/// Gives the date and the clock of `at` in `zone`, for example
/// `2026-12-03 3:45 PM`.
#[must_use]
pub fn date_clock<Tz>(at: &DateTime<impl TimeZone>, zone: &Tz) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    text(at, zone, DATE_CLOCK_FORMAT)
}

/// Gives the date and the clock of `at` in `zone` with the seconds, for example
/// `2026-12-03 3:45:12 PM`.
#[must_use]
pub fn date_clock_seconds<Tz>(at: &DateTime<impl TimeZone>, zone: &Tz) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    text(at, zone, DATE_CLOCK_SECONDS_FORMAT)
}

/// Gives the RFC 3339 time `text` in `zone`, as [`date_clock_seconds`] writes it,
/// for example `2026-12-03 3:45:12 PM`. The offset that `text` carries does not
/// reach the result.
///
/// Text that is not an RFC 3339 time comes back unchanged.
#[must_use]
pub fn rfc3339_date_clock_seconds<Tz>(text: &str, zone: &Tz) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    DateTime::parse_from_rfc3339(text)
        .map_or_else(|_| text.to_string(), |at| date_clock_seconds(&at, zone))
}

/// Gives `at` in `zone`, as the chrono format `format` writes it.
#[expect(
    clippy::disallowed_methods,
    reason = "this function is the one entrance that the ban points to"
)]
fn text<Tz>(at: &DateTime<impl TimeZone>, zone: &Tz, format: &str) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    at.with_timezone(zone).format(format).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};

    /// An instant of 2026-12-03 in UTC.
    fn at(hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 3, hour, minute, second)
            .single()
            .expect("the instant is valid")
    }

    /// The four texts of one instant, in the order of the functions above.
    fn texts<Tz>(at: &DateTime<impl TimeZone>, zone: &Tz) -> [String; 4]
    where
        Tz: TimeZone,
        Tz::Offset: Display,
    {
        [
            clock(at, zone),
            clock_seconds(at, zone),
            date_clock(at, zone),
            date_clock_seconds(at, zone),
        ]
    }

    #[test]
    fn an_hour_of_one_digit_has_no_leading_zero_and_no_leading_space() {
        assert_eq!(
            texts(&at(15, 45, 12), &Utc),
            [
                "3:45 PM",
                "3:45:12 PM",
                "2026-12-03 3:45 PM",
                "2026-12-03 3:45:12 PM"
            ]
        );
    }

    #[test]
    fn midnight_is_12_am() {
        assert_eq!(
            texts(&at(0, 0, 0), &Utc),
            [
                "12:00 AM",
                "12:00:00 AM",
                "2026-12-03 12:00 AM",
                "2026-12-03 12:00:00 AM"
            ]
        );
    }

    #[test]
    fn noon_is_12_pm() {
        assert_eq!(
            texts(&at(12, 0, 0), &Utc),
            [
                "12:00 PM",
                "12:00:00 PM",
                "2026-12-03 12:00 PM",
                "2026-12-03 12:00:00 PM"
            ]
        );
    }

    /// The date moves with the zone too: 20:30 UTC is the next day in Tokyo.
    #[test]
    fn the_text_is_in_the_zone_of_the_reader() {
        let tokyo = FixedOffset::east_opt(9 * 3600).expect("the offset is valid");
        let expected = [
            "5:30 AM",
            "5:30:07 AM",
            "2026-12-04 5:30 AM",
            "2026-12-04 5:30:07 AM",
        ];
        let instant = at(20, 30, 7);
        assert_eq!(texts(&instant, &tokyo), expected);
        let new_york = FixedOffset::west_opt(5 * 3600).expect("the offset is valid");
        assert_eq!(
            texts(&instant.with_timezone(&new_york), &tokyo),
            expected,
            "the zone of the instant does not reach the text"
        );
    }

    #[test]
    fn an_rfc_3339_time_gives_its_text_in_the_zone_of_the_reader() {
        let west = FixedOffset::west_opt(4 * 3600).expect("the offset is valid");
        for (text, expected) in [
            ("2026-05-25T18:43:05.109Z", "2026-05-25 2:43:05 PM"),
            ("2026-05-25T18:43:05Z", "2026-05-25 2:43:05 PM"),
            // The date moves with the zone.
            ("2026-05-25T01:30:00Z", "2026-05-24 9:30:00 PM"),
            ("2026-05-25T18:43:05+09:00", "2026-05-25 5:43:05 AM"),
        ] {
            assert_eq!(rfc3339_date_clock_seconds(text, &west), expected, "{text}");
        }
    }

    #[test]
    fn text_that_is_not_an_rfc_3339_time_comes_back_unchanged() {
        for text in ["not-a-timestamp", ""] {
            assert_eq!(rfc3339_date_clock_seconds(text, &Utc), text);
        }
    }

    #[test]
    fn each_width_is_the_width_of_the_longest_text_of_a_day() {
        let mut longest = [0; 4];
        for hour in 0..24 {
            for (width, text) in longest.iter_mut().zip(texts(&at(hour, 45, 12), &Utc)) {
                *width = text.len().max(*width);
            }
        }
        assert_eq!(
            longest,
            [
                CLOCK_WIDTH,
                CLOCK_SECONDS_WIDTH,
                DATE_CLOCK_WIDTH,
                DATE_CLOCK_SECONDS_WIDTH
            ]
        );
    }

    /// The last instant of chrono is past the end of its calendar in a zone that
    /// is east of UTC. The text must not panic there.
    #[test]
    fn the_ends_of_the_calendar_give_a_text_in_each_zone() {
        let east = FixedOffset::east_opt(14 * 3600).expect("the offset is valid");
        let west = FixedOffset::west_opt(12 * 3600).expect("the offset is valid");
        for instant in [DateTime::<Utc>::MIN_UTC, DateTime::<Utc>::MAX_UTC] {
            for zone in [east, west] {
                for text in texts(&instant, &zone) {
                    assert!(text.ends_with(" AM") || text.ends_with(" PM"), "{text:?}");
                }
            }
        }
    }
}
