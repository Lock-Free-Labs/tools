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
//! # The two time crates
//!
//! Each function takes a time of `jiff` or a time of `chrono`, together with a zone
//! of the same crate. The text of one instant is the same for the two:
//!
//! | The crate | The instant | The zone of the system |
//! | --- | --- | --- |
//! | `jiff` | [`jiff::Timestamp`] or [`jiff::ZonedDateTime`] | [`system_zone`] |
//! | `chrono` | [`chrono::DateTime`] | [`chrono::Local`] |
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
//! bans the `format` methods of `chrono` and the `strftime` methods of `jiff`, and
//! such a call states its reason with an `#[expect]`.

use std::fmt::Display;

use chrono::{DateTime, FixedOffset, TimeZone};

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

/// An instant that has a text in the time zone `Zone`.
///
/// A caller does not call [`At::text`]. It calls one of the functions of this
/// crate, for example [`clock`], and the bound of that function finds the
/// implementation.
pub trait At<Zone> {
    /// Gives this instant in `zone`, as `form` writes it.
    fn text(&self, zone: &Zone, form: Form) -> String;
}

impl<T, Zone> At<Zone> for DateTime<T>
where
    T: TimeZone,
    Zone: TimeZone,
    Zone::Offset: Display,
{
    #[expect(
        clippy::disallowed_methods,
        reason = "this function is the one entrance that the ban of chrono points to"
    )]
    fn text(&self, zone: &Zone, form: Form) -> String {
        self.with_timezone(zone).format(form.0).to_string()
    }
}

impl At<jiff::tz::TimeZone> for jiff::Timestamp {
    #[expect(
        clippy::disallowed_methods,
        reason = "this function is the one entrance that the ban of jiff points to"
    )]
    fn text(&self, zone: &jiff::tz::TimeZone, form: Form) -> String {
        zone.to_datetime(*self).strftime(form.0).to_string()
    }
}

impl At<jiff::tz::TimeZone> for jiff::ZonedDateTime {
    fn text(&self, zone: &jiff::tz::TimeZone, form: Form) -> String {
        self.timestamp().text(zone, form)
    }
}

/// A time zone whose crate reads RFC 3339 text as an `Instant`.
///
/// `Instant` tells the implementations apart. Without it, the implementation for
/// each zone of chrono conflicts with one for the zone of a different crate. The
/// compiler finds `Instant` from the zone, thus a caller never names it.
pub trait ReadsRfc3339<Instant> {
    /// Reads `text`, or gives `None` when this crate does not read it as a time.
    fn read(text: &str) -> Option<Instant>;
}

impl<Zone: TimeZone> ReadsRfc3339<DateTime<FixedOffset>> for Zone {
    fn read(text: &str) -> Option<DateTime<FixedOffset>> {
        DateTime::parse_from_rfc3339(text).ok()
    }
}

impl ReadsRfc3339<jiff::Timestamp> for jiff::tz::TimeZone {
    fn read(text: &str) -> Option<jiff::Timestamp> {
        text.parse().ok()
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
pub fn system_zone() -> jiff::tz::TimeZone {
    zone_or_machine(jiff::tz::TimeZone::try_system())
}

/// Gives `zone`, the answer of [`jiff::tz::TimeZone::try_system`], or the zone of
/// the machine when that answer is an error. The last choice is UTC.
fn zone_or_machine(zone: Result<jiff::tz::TimeZone, jiff::Error>) -> jiff::tz::TimeZone {
    zone.or_else(|_| jiff::tz::TimeZone::try_system_with_tz_env(None))
        .unwrap_or(jiff::tz::TimeZone::UTC)
}

/// Gives the clock of `at` in `zone`, for example `3:45 PM`.
#[must_use]
pub fn clock<Zone>(at: &impl At<Zone>, zone: &Zone) -> String {
    at.text(zone, CLOCK)
}

/// Gives the clock of `at` in `zone` with the seconds, for example `3:45:12 PM`.
#[must_use]
pub fn clock_seconds<Zone>(at: &impl At<Zone>, zone: &Zone) -> String {
    at.text(zone, CLOCK_SECONDS)
}

/// Gives the date and the clock of `at` in `zone`, for example
/// `2026-12-03 3:45 PM`.
#[must_use]
pub fn date_clock<Zone>(at: &impl At<Zone>, zone: &Zone) -> String {
    at.text(zone, DATE_CLOCK)
}

/// Gives the date and the clock of `at` in `zone` with the seconds, for example
/// `2026-12-03 3:45:12 PM`.
#[must_use]
pub fn date_clock_seconds<Zone>(at: &impl At<Zone>, zone: &Zone) -> String {
    at.text(zone, DATE_CLOCK_SECONDS)
}

/// Gives the RFC 3339 time `text` in `zone`, as [`date_clock_seconds`] writes it,
/// for example `2026-12-03 3:45:12 PM`. The offset that `text` carries does not
/// reach the result.
///
/// The crate of `zone` reads the text, and text that it does not read as a time comes
/// back unchanged. The two crates part company on some text:
///
/// - `jiff` also reads the shorter forms of [`jiff::fmt::temporal`], for example
///   `2026-12-03T13Z`, `20261203T130509Z` and `2026-12-03T13:05:09-05`.
/// - `jiff` reads a second of 60 as 59, and `chrono` keeps the 60.
/// - `jiff` does not read a fraction of more than 9 digits, which `chrono` cuts.
#[must_use]
pub fn rfc3339_date_clock_seconds<Zone, Instant>(text: &str, zone: &Zone) -> String
where
    Zone: ReadsRfc3339<Instant>,
    Instant: At<Zone>,
{
    Zone::read(text).map_or_else(|| text.to_string(), |at| date_clock_seconds(&at, zone))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    /// An instant of 2026-12-03 in UTC.
    fn at(hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 3, hour, minute, second)
            .single()
            .expect("the instant is valid")
    }

    /// The four texts of one instant, in the order of the functions above.
    fn texts<Zone>(at: &impl At<Zone>, zone: &Zone) -> [String; 4] {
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

    /// The zone of the clock changes in the tests, in the database of each crate.
    const NEW_YORK: &str = "America/New_York";

    /// [`NEW_YORK`] as a zone of chrono and as a zone of jiff.
    fn new_york() -> (chrono_tz::Tz, jiff::tz::TimeZone) {
        (
            NEW_YORK.parse().expect("chrono-tz holds the zone"),
            jiff::tz::TimeZone::get(NEW_YORK)
                .expect("the time zone database of the system holds the zone: install tzdata"),
        )
    }

    /// The zone `seconds` east of UTC, as a zone of chrono and as a zone of jiff.
    fn fixed(seconds: i32) -> (FixedOffset, jiff::tz::TimeZone) {
        let offset = jiff::tz::Offset::from_seconds(seconds).expect("the offset is valid");
        (
            FixedOffset::east_opt(seconds).expect("the offset is valid"),
            jiff::tz::TimeZone::fixed(offset),
        )
    }

    /// The four texts of the instant `second` seconds after the epoch, in `zones`.
    /// Fails when a time of jiff gives a text that differs from the time of chrono.
    fn same_texts<Tz>(second: i64, zones: &(Tz, jiff::tz::TimeZone)) -> [String; 4]
    where
        Tz: TimeZone,
        Tz::Offset: Display,
    {
        let (chrono_zone, jiff_zone) = zones;
        let expected = texts(
            &DateTime::from_timestamp(second, 0).expect("chrono holds the instant"),
            chrono_zone,
        );
        let instant = jiff::Timestamp::from_second(second).expect("jiff holds the instant");
        assert_eq!(texts(&instant, jiff_zone), expected, "{instant}");
        // The zone of the time itself does not reach the text.
        let (_, tokyo) = fixed(9 * 3600);
        let zoned = instant.to_zoned_datetime(tokyo);
        assert_eq!(texts(&zoned, jiff_zone), expected, "{zoned}");
        expected
    }

    #[test]
    fn a_time_of_jiff_gives_the_text_of_chrono_in_a_fixed_zone() {
        let start = at(0, 0, 0).timestamp();
        for offset in [
            0,
            9 * 3600,
            5 * 3600 + 1800,
            -5 * 3600,
            14 * 3600,
            -12 * 3600,
        ] {
            let zones = fixed(offset);
            // Each hour of a day, and a minute and a second of one digit.
            for hour in 0..24 {
                same_texts(start + hour * 3600 + 5 * 60 + 9, &zones);
            }
        }
        assert_eq!(
            same_texts(start, &fixed(-5 * 3600)),
            [
                "7:00 PM",
                "7:00:00 PM",
                "2026-12-02 7:00 PM",
                "2026-12-02 7:00:00 PM"
            ]
        );
    }

    #[test]
    fn a_time_of_jiff_gives_the_text_of_chrono_on_each_side_of_a_clock_change() {
        let zones = new_york();
        for (utc, expected) in [
            // The clocks go forward: 2:00 AM becomes 3:00 AM.
            ("2026-03-08T06:59:59Z", "2026-03-08 1:59:59 AM"),
            ("2026-03-08T07:00:00Z", "2026-03-08 3:00:00 AM"),
            // The clocks go back: 2:00 AM becomes 1:00 AM.
            ("2026-11-01T05:59:59Z", "2026-11-01 1:59:59 AM"),
            ("2026-11-01T06:00:00Z", "2026-11-01 1:00:00 AM"),
        ] {
            let instant = DateTime::parse_from_rfc3339(utc).expect("the text is RFC 3339");
            let [.., date_clock_seconds] = same_texts(instant.timestamp(), &zones);
            assert_eq!(date_clock_seconds, expected, "{utc}");
            for text in [
                rfc3339_date_clock_seconds(utc, &zones.0),
                rfc3339_date_clock_seconds(utc, &zones.1),
            ] {
                assert_eq!(text, expected, "{utc}");
            }
        }
    }

    #[test]
    fn a_zone_of_jiff_gives_the_rfc_3339_text_of_a_zone_of_chrono() {
        let (chrono_zone, jiff_zone) = fixed(-4 * 3600);
        for text in [
            "2026-05-25T18:43:05Z",
            "2026-05-25T18:43:05.109Z",
            "2026-05-25T18:43:05.123456789Z",
            "2026-05-25 18:43:05Z",
            "2026-05-25T01:30:00+00:00",
            "2026-05-25T18:43:05+09:00",
            // Neither crate reads one of these as a time, thus each one stays unchanged.
            "2026-05-25T18:43:05",
            "2026-05-25",
            "not-a-timestamp",
            "",
        ] {
            assert_eq!(
                rfc3339_date_clock_seconds(text, &jiff_zone),
                rfc3339_date_clock_seconds(text, &chrono_zone),
                "{text}"
            );
        }
    }

    /// Each text that the documentation of [`rfc3339_date_clock_seconds`] names, with
    /// the result for a zone of chrono and the result for a zone of jiff.
    #[test]
    fn the_two_crates_part_company_on_the_text_that_the_documentation_names() {
        let (chrono_zone, jiff_zone) = fixed(-4 * 3600);
        for (text, chrono_text, jiff_text) in [
            ("2026-12-03T13Z", "2026-12-03T13Z", "2026-12-03 9:00:00 AM"),
            (
                "20261203T130509Z",
                "20261203T130509Z",
                "2026-12-03 9:05:09 AM",
            ),
            (
                "2026-12-03T13:05:09-05",
                "2026-12-03T13:05:09-05",
                "2026-12-03 2:05:09 PM",
            ),
            (
                "2026-12-03T13:05:60Z",
                "2026-12-03 9:05:60 AM",
                "2026-12-03 9:05:59 AM",
            ),
            (
                "2026-12-03T13:05:09.1234567890Z",
                "2026-12-03 9:05:09 AM",
                "2026-12-03T13:05:09.1234567890Z",
            ),
        ] {
            assert_eq!(
                [
                    rfc3339_date_clock_seconds(text, &chrono_zone),
                    rfc3339_date_clock_seconds(text, &jiff_zone),
                ],
                [chrono_text, jiff_text],
                "{text}"
            );
        }
    }

    #[test]
    fn a_tz_value_that_names_no_zone_gives_the_zone_of_the_machine() {
        let zone =
            |tz: Option<&[u8]>| zone_or_machine(jiff::tz::TimeZone::try_system_with_tz_env(tz));
        assert_eq!(
            zone(Some(b"JST-9")).to_offset(jiff::Timestamp::UNIX_EPOCH),
            jiff::tz::offset(9)
        );
        assert_eq!(zone(Some(b"")), jiff::tz::TimeZone::UTC);
        assert_eq!(zone(Some(b"America/New_Yrok")), zone(None));
    }

    #[test]
    fn the_ends_of_the_calendar_of_jiff_give_the_text_of_chrono() {
        for instant in [jiff::Timestamp::MIN, jiff::Timestamp::MAX] {
            for offset in [14 * 3600, -12 * 3600] {
                same_texts(instant.as_second(), &fixed(offset));
            }
        }
    }
}
