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
//! instant, or RFC 3339 text for [`rfc3339_date_clock_seconds`]. A tool gives the
//! zone of the system, and a test gives a fixed zone. The zone of the time itself
//! does not reach the result. Thus a time that arrives in UTC cannot print as UTC
//! by accident.
//!
//! The instant is a [`jiff::Timestamp`] or a [`jiff::ZonedDateTime`], and
//! [`system_zone`] gives the zone of the system.
//!
//! # Columns
//!
//! The hour has no leading zero and no leading space, thus the width of a text
//! changes with the hour. A column of times pads each text on the right to the
//! matching width constant:
//!
//! ```
//! use clocktext::{clock_seconds, CLOCK_SECONDS_WIDTH};
//! use jiff::{tz::TimeZone, Timestamp};
//!
//! let at: Timestamp = "2026-12-03T13:05:09Z".parse()?;
//! let cell = format!("{:<CLOCK_SECONDS_WIDTH$}|", clock_seconds(&at, &TimeZone::UTC));
//! assert_eq!(cell, "1:05:09 PM |");
//! # Ok::<(), jiff::Error>(())
//! ```
//!
//! # What this crate is not for
//!
//! A time that a program reads keeps the format of that program: a file name, an
//! API parameter, a signature, or a log field. The `clippy.toml` of the workspace
//! bans the `strftime` methods of `jiff`, and such a call states its reason with an
//! `#[expect]`.

use jiff::{tz::TimeZone, Timestamp, ZonedDateTime};

/// One of the four texts of this crate, as a format string. `%-I` is the hour of
/// the 12-hour clock with no padding.
///
/// The field is private and no function gives a value. Thus no other crate can
/// write a format of its own through [`At::text`], which the ban does not see.
#[derive(Clone, Copy, Debug)]
pub struct Form(&'static str);

/// The form of [`clock`].
const CLOCK: Form = Form("%-I:%M %p");

/// The form of [`clock_seconds`].
const CLOCK_SECONDS: Form = Form("%-I:%M:%S %p");

/// The form of [`date_clock`].
const DATE_CLOCK: Form = Form("%Y-%m-%d %-I:%M %p");

/// The form of [`date_clock_seconds`].
const DATE_CLOCK_SECONDS: Form = Form("%Y-%m-%d %-I:%M:%S %p");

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

/// An instant that has a text in a time zone.
///
/// A caller does not call [`At::text`]. It calls one of the functions of this
/// crate, for example [`clock`].
pub trait At {
    /// Gives this instant in `zone`, as `form` writes it.
    fn text(&self, zone: &TimeZone, form: Form) -> String;
}

impl At for Timestamp {
    #[expect(
        clippy::disallowed_methods,
        reason = "this function is the one entrance that the ban of jiff points to"
    )]
    fn text(&self, zone: &TimeZone, form: Form) -> String {
        zone.to_datetime(*self).strftime(form.0).to_string()
    }
}

impl At for ZonedDateTime {
    fn text(&self, zone: &TimeZone, form: Form) -> String {
        self.timestamp().text(zone, form)
    }
}

/// Gives the zone of the reader: the zone that `TZ` names, or the zone of the
/// machine when `TZ` is not set or `jiff` cannot read its value. A machine with no
/// zone that `jiff` can read gives UTC.
///
/// `jiff` keeps its answer for 5 minutes. Thus a program that runs for a long time
/// asks again at each frame.
#[must_use]
#[expect(
    clippy::disallowed_methods,
    reason = "this function is the one entrance that the ban of the system zone points to"
)]
pub fn system_zone() -> TimeZone {
    zone_or_machine(TimeZone::try_system())
}

/// Gives `zone`, the answer of [`TimeZone::try_system`], or the zone of
/// the machine when that answer is an error. The last choice is UTC.
fn zone_or_machine(zone: Result<TimeZone, jiff::Error>) -> TimeZone {
    zone.or_else(|_| TimeZone::try_system_with_tz_env(None))
        .unwrap_or(TimeZone::UTC)
}

/// Gives the clock of `at` in `zone`, for example `3:45 PM`.
#[must_use]
pub fn clock(at: &impl At, zone: &TimeZone) -> String {
    at.text(zone, CLOCK)
}

/// Gives the clock of `at` in `zone` with the seconds, for example `3:45:12 PM`.
#[must_use]
pub fn clock_seconds(at: &impl At, zone: &TimeZone) -> String {
    at.text(zone, CLOCK_SECONDS)
}

/// Gives the date and the clock of `at` in `zone`, for example
/// `2026-12-03 3:45 PM`.
#[must_use]
pub fn date_clock(at: &impl At, zone: &TimeZone) -> String {
    at.text(zone, DATE_CLOCK)
}

/// Gives the date and the clock of `at` in `zone` with the seconds, for example
/// `2026-12-03 3:45:12 PM`.
#[must_use]
pub fn date_clock_seconds(at: &impl At, zone: &TimeZone) -> String {
    at.text(zone, DATE_CLOCK_SECONDS)
}

/// Gives the RFC 3339 time `text` in `zone`, as [`date_clock_seconds`] writes it,
/// for example `2026-12-03 3:45:12 PM`. The offset that `text` carries does not
/// reach the result.
///
/// `jiff` reads the text, and text that it does not read as a time comes back
/// unchanged. Some text of the two kinds is not usual:
///
/// - `jiff` also reads the shorter forms of [`jiff::fmt::temporal`], for example
///   `2026-12-03T13Z`, `20261203T130509Z` and `2026-12-03T13:05:09-05`.
/// - `jiff` reads a second of 60 as 59.
/// - `jiff` does not read a fraction of more than 9 digits.
#[must_use]
pub fn rfc3339_date_clock_seconds(text: &str, zone: &TimeZone) -> String {
    text.parse::<Timestamp>()
        .map_or_else(|_| text.to_string(), |at| date_clock_seconds(&at, zone))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::{offset, Offset};

    /// An instant of 2026-12-03 in UTC.
    fn at(hour: i8, minute: i8, second: i8) -> Timestamp {
        jiff::civil::date(2026, 12, 3)
            .at(hour, minute, second, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .expect("the instant is valid")
            .timestamp()
    }

    /// The zone `hours` east of UTC.
    fn east(hours: i8) -> TimeZone {
        TimeZone::fixed(offset(hours))
    }

    /// The four texts of one instant, in the order of the functions above.
    fn texts(at: &impl At, zone: &TimeZone) -> [String; 4] {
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
            texts(&at(15, 45, 12), &TimeZone::UTC),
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
            texts(&at(0, 0, 0), &TimeZone::UTC),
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
            texts(&at(12, 0, 0), &TimeZone::UTC),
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
        let tokyo = east(9);
        let expected = [
            "5:30 AM",
            "5:30:07 AM",
            "2026-12-04 5:30 AM",
            "2026-12-04 5:30:07 AM",
        ];
        let instant = at(20, 30, 7);
        assert_eq!(texts(&instant, &tokyo), expected);
        assert_eq!(
            texts(&instant.to_zoned_datetime(east(-5)), &tokyo),
            expected,
            "the zone of the instant does not reach the text"
        );
    }

    /// The offset of India is not a count of full hours.
    #[test]
    fn a_zone_can_have_an_offset_with_minutes() {
        let india = TimeZone::fixed(
            Offset::from_seconds(5 * 3600 + 30 * 60).expect("the offset of India is valid"),
        );
        assert_eq!(
            date_clock_seconds(&at(20, 5, 9), &india),
            "2026-12-04 1:35:09 AM"
        );
    }

    #[test]
    fn an_rfc_3339_time_gives_its_text_in_the_zone_of_the_reader() {
        for (text, expected) in [
            ("2026-05-25T18:43:05.109Z", "2026-05-25 2:43:05 PM"),
            ("2026-05-25T18:43:05.123456789Z", "2026-05-25 2:43:05 PM"),
            ("2026-05-25T18:43:05Z", "2026-05-25 2:43:05 PM"),
            ("2026-05-25 18:43:05Z", "2026-05-25 2:43:05 PM"),
            // The date moves with the zone.
            ("2026-05-25T01:30:00Z", "2026-05-24 9:30:00 PM"),
            ("2026-05-25T01:30:00+00:00", "2026-05-24 9:30:00 PM"),
            ("2026-05-25T18:43:05+09:00", "2026-05-25 5:43:05 AM"),
        ] {
            assert_eq!(
                rfc3339_date_clock_seconds(text, &east(-4)),
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn text_that_is_not_an_rfc_3339_time_comes_back_unchanged() {
        for text in ["not-a-timestamp", "", "2026-05-25", "2026-05-25T18:43:05"] {
            assert_eq!(rfc3339_date_clock_seconds(text, &TimeZone::UTC), text);
        }
    }

    /// Each text that the documentation of [`rfc3339_date_clock_seconds`] names.
    #[test]
    fn the_text_that_is_not_usual_gives_what_the_documentation_tells() {
        for (text, expected) in [
            ("2026-12-03T13Z", "2026-12-03 9:00:00 AM"),
            ("20261203T130509Z", "2026-12-03 9:05:09 AM"),
            ("2026-12-03T13:05:09-05", "2026-12-03 2:05:09 PM"),
            ("2026-12-03T13:05:60Z", "2026-12-03 9:05:59 AM"),
            (
                "2026-12-03T13:05:09.1234567890Z",
                "2026-12-03T13:05:09.1234567890Z",
            ),
        ] {
            assert_eq!(
                rfc3339_date_clock_seconds(text, &east(-4)),
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn each_width_is_the_width_of_the_longest_text_of_a_day() {
        let mut longest = [0; 4];
        for hour in 0..24 {
            for (width, text) in longest
                .iter_mut()
                .zip(texts(&at(hour, 45, 12), &TimeZone::UTC))
            {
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

    /// The last instant of jiff is on the last day of its calendar in a zone that is
    /// east of UTC. The text must not panic there.
    #[test]
    fn the_ends_of_the_calendar_give_a_text_in_each_zone() {
        for (instant, zone, expected) in [
            (Timestamp::MIN, east(-12), "-9999-01-01 1:59:59 PM"),
            (Timestamp::MIN, east(14), "-9999-01-02 3:59:59 PM"),
            (Timestamp::MAX, east(-12), "9999-12-30 10:00:00 AM"),
            (Timestamp::MAX, east(14), "9999-12-31 12:00:00 PM"),
        ] {
            assert_eq!(date_clock_seconds(&instant, &zone), expected);
        }
    }

    #[test]
    fn the_text_is_right_on_each_side_of_a_clock_change() {
        let new_york = TimeZone::get("America/New_York")
            .expect("the time zone database of the system holds the zone: install tzdata");
        for (utc, expected) in [
            // The clocks go forward: 2:00 AM becomes 3:00 AM.
            ("2026-03-08T06:59:59Z", "2026-03-08 1:59:59 AM"),
            ("2026-03-08T07:00:00Z", "2026-03-08 3:00:00 AM"),
            // The clocks go back: 2:00 AM becomes 1:00 AM.
            ("2026-11-01T05:59:59Z", "2026-11-01 1:59:59 AM"),
            ("2026-11-01T06:00:00Z", "2026-11-01 1:00:00 AM"),
        ] {
            assert_eq!(
                rfc3339_date_clock_seconds(utc, &new_york),
                expected,
                "{utc}"
            );
        }
    }

    #[test]
    fn a_tz_value_that_names_no_zone_gives_the_zone_of_the_machine() {
        let zone = |tz: Option<&[u8]>| zone_or_machine(TimeZone::try_system_with_tz_env(tz));
        assert_eq!(
            zone(Some(b"JST-9")).to_offset(Timestamp::UNIX_EPOCH),
            offset(9)
        );
        assert_eq!(zone(Some(b"")), TimeZone::UTC);
        assert_eq!(zone(Some(b"America/New_Yrok")), zone(None));
    }
}
