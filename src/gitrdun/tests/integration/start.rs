//! Holds the start of a search: what each form of `--start` means.
//!
//! Each test gives `parse_start` a fixed `now`, thus no test reads the clock.

use chrono::{DateTime, Local, TimeZone};
use gitrdun::date::{parse_start, parse_time_string};

/// A local time that exists in each time zone that these tests can run in.
fn local(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("a local time that exists one time")
}

/// Sunday, December 20, 2026, at 5:39 PM.
fn sunday_afternoon() -> DateTime<Local> {
    local(2026, 12, 20, 17, 39)
}

/// Makes sure that each text gives the same start from `now`.
fn assert_start(texts: &[&str], now: DateTime<Local>, expected: DateTime<Local>) {
    for text in texts {
        let start = parse_start(text, now)
            .unwrap_or_else(|error| panic!("`{text}` must be a start: {error}"));
        assert_eq!(start, expected, "the start of `{text}` from {now}");
    }
}

/// The message of the refusal of `text`.
fn refusal(text: &str, now: DateTime<Local>) -> String {
    match parse_start(text, now) {
        Ok(start) => panic!("`{text}` must be refused, and it gave {start}"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn today_starts_at_midnight() {
    assert_start(
        &["today", "Today", " today "],
        sunday_afternoon(),
        local(2026, 12, 20, 0, 0),
    );
}

#[test]
fn yesterday_starts_at_the_midnight_before() {
    assert_start(
        &["yesterday"],
        sunday_afternoon(),
        local(2026, 12, 19, 0, 0),
    );
}

#[test]
fn yesterday_crosses_the_start_of_a_year() {
    assert_start(
        &["yesterday"],
        local(2026, 1, 1, 9, 0),
        local(2025, 12, 31, 0, 0),
    );
}

/// The case of issue #1022: on a Sunday, `monday` is the Monday of six days ago,
/// and not a mirror image of the next Monday.
#[test]
fn a_weekday_before_today_is_the_most_recent_one() {
    assert_start(
        &["monday", "Monday", "mon", "last monday", "Last Monday"],
        sunday_afternoon(),
        local(2026, 12, 14, 0, 0),
    );
    assert_start(&["saturday"], sunday_afternoon(), local(2026, 12, 19, 0, 0));
}

#[test]
fn the_weekday_of_today_is_today() {
    assert_start(&["sunday"], sunday_afternoon(), local(2026, 12, 20, 0, 0));
}

#[test]
fn a_date_starts_at_its_midnight() {
    assert_start(
        &["2026-12-01", "1 December 2026", "1/12/2026"],
        sunday_afternoon(),
        local(2026, 12, 1, 0, 0),
    );
    assert_start(
        &["2026-12-01T12:30:00", "2026-12-01 12:30:00"],
        sunday_afternoon(),
        local(2026, 12, 1, 12, 30),
    );
}

#[test]
fn a_duration_goes_back_from_now() {
    let now = local(2026, 1, 30, 17, 39);
    assert_start(&["30m", "30 minutes"], now, local(2026, 1, 30, 17, 9));
    assert_start(
        &["24h", "1d", "24 hours ago"],
        now,
        local(2026, 1, 29, 17, 39),
    );
    assert_start(
        &["7d", "1w", "7 days", "last week"],
        now,
        local(2026, 1, 23, 17, 39),
    );
    assert_start(
        &["2w", "2 weeks", "2 weeks ago"],
        now,
        local(2026, 1, 16, 17, 39),
    );
}

/// `chrono-english` reads only the first three letters of a word, thus it reads
/// `last month` as the last Monday.
#[test]
fn a_month_goes_back_to_the_midnight_of_the_same_day() {
    assert_start(
        &["last month", "1 month ago", "1 month"],
        sunday_afternoon(),
        local(2026, 11, 20, 0, 0),
    );
    assert_start(
        &["last year", "12 months"],
        sunday_afternoon(),
        local(2025, 12, 20, 0, 0),
    );
    assert_start(
        &["1 month"],
        local(2026, 3, 31, 9, 0),
        local(2026, 2, 28, 0, 0),
    );
}

#[test]
fn the_name_of_a_month_is_the_most_recent_one() {
    assert_start(
        &["february", "last february"],
        sunday_afternoon(),
        local(2026, 2, 1, 0, 0),
    );
    assert_start(
        &["february"],
        local(2026, 1, 30, 9, 0),
        local(2025, 2, 1, 0, 0),
    );
}

/// `abs()` changed a start in the future to a start in the past, thus the report
/// gave the commits of a range that nobody asked for.
#[test]
fn a_start_in_the_future_is_refused() {
    for text in ["2027-01-15", "tomorrow", "next friday", "Next Friday"] {
        let message = refusal(text, sunday_afternoon());
        assert!(
            message.contains(text) && message.contains("in the future"),
            "the refusal of `{text}` must name the text and the cause: {message}"
        );
        assert!(
            message.contains("--start"),
            "the refusal of `{text}` must tell what to write: {message}"
        );
    }
}

/// None of these texts can stop the program with a panic.
#[test]
fn a_text_that_is_not_a_start_is_refused() {
    for text in [
        "",
        "invalid",
        "7x",
        "99999999999999999999d",
        "9223372036854775807w",
        "9223372036854775807h",
        "2000000000 weeks",
        "4000000000 years",
        "2026-13-45",
        "日本語",
        "abé",
        "7日",
    ] {
        let message = refusal(text, sunday_afternoon());
        assert!(
            message.contains("--start"),
            "the refusal of `{text}` must tell what to write: {message}"
        );
    }
}

/// Makes sure that `--end` refuses each text.
fn assert_end_is_refused(texts: &[&str]) {
    for text in texts {
        assert!(
            parse_time_string(text).is_err(),
            "the end `{text}` must be refused"
        );
    }
}

/// `chrono-english` calculates with a number before it looks at its size, and
/// that calculation panics.
#[test]
fn a_start_with_a_number_that_is_too_large_is_refused() {
    for text in [
        "2000000000dayz",
        "-2000000000d",
        "2000000000yea",
        "4294967290pm",
        "may.4294967290pm",
        "1 may.4294967290pm",
        "1 jan.4294967295pm",
        "2026-01-01T12:00:00+4294967295:00",
    ] {
        let message = refusal(text, sunday_afternoon());
        assert!(
            message.contains("--start"),
            "the refusal of `{text}` must tell what to write: {message}"
        );
    }
}

#[test]
fn an_end_with_a_number_that_is_too_large_is_refused() {
    assert_end_is_refused(&["-2000000000d", "-2147483648d", "may.4294967290pm"]);
}

/// `chrono-english` takes the character after a `.` as the fraction of a second.
#[test]
fn a_point_with_no_digit_after_it_is_refused() {
    let texts = ["2026-01-01T12:00:00.Z", "2026-01-01 12:00:00. 5"];
    for text in texts {
        let message = refusal(text, sunday_afternoon());
        assert!(
            message.contains("--start"),
            "the refusal of `{text}` must tell what to write: {message}"
        );
    }
    assert_end_is_refused(&texts);
}

/// `chrono-english` cuts words at a byte index.
#[test]
fn an_end_that_is_not_ascii_is_refused() {
    assert_end_is_refused(&["3 é€", "日本語"]);
}

/// The refusal of a large number does not reach a number at the limit, or the
/// digits of a fraction of a second.
#[test]
fn a_number_at_the_limit_and_a_long_fraction_are_read() {
    for text in ["604800 seconds ago", "2026-01-31T14:30:00.123456789Z"] {
        let end = parse_time_string(text);
        assert!(end.is_ok(), "the end `{text}` must be read: {end:?}");
    }
    let start = parse_start("2026-12-01T12:30:00.123456789", sunday_afternoon());
    assert!(start.is_ok(), "the start must be read: {start:?}");
}

/// The words of the grammar of `chrono-english`, and some texts near its limits.
const WORDS: [&str; 21] = [
    "may",
    "may1",
    "1 may",
    "2 days",
    "1",
    "999999",
    "2000000000",
    "4294967290",
    "1:30:30",
    ":",
    ".",
    "-",
    "+",
    "/",
    ",",
    " ",
    "pm",
    "dayz",
    "é",
    "last ",
    "Z",
];

/// The largest count of words in one text.
const MAX_WORDS: usize = 4;

/// `chrono-english` calculates before it looks at a size, and that calculation
/// panics. A list of known texts missed such a text two times, thus this test
/// reads each combination of the words.
#[test]
fn no_combination_of_the_words_of_a_date_causes_a_panic() {
    let now = sunday_afternoon();
    let mut texts = vec![String::new()];
    let mut panicked = Vec::new();
    for _ in 0..MAX_WORDS {
        texts = texts
            .iter()
            .flat_map(|text| WORDS.iter().map(move |word| format!("{text}{word}")))
            .collect();
        for text in &texts {
            let read = std::panic::catch_unwind(|| {
                let _ = parse_start(text, now);
                let _ = parse_time_string(text);
            });
            if read.is_err() {
                panicked.push(text.clone());
            }
        }
    }
    assert!(
        panicked.is_empty(),
        "these texts cause a panic: {panicked:?}"
    );
}
