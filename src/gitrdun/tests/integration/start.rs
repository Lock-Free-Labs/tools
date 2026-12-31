//! Holds how `gitrdun` reads the text of `--start` and of `--end`.

use std::borrow::Borrow;
use std::collections::HashSet;

use crate::support::local;
use gitrdun::date::{parse_end, parse_start};
#[cfg(unix)]
use gitscratch::testing::{child_ran, run_child_half};
use jiff::{SignedDuration, ZonedDateTime};

/// Sunday, December 20, 2026, at 5:39 PM.
fn sunday_afternoon() -> ZonedDateTime {
    local(2026, 12, 20, 17, 39)
}

/// Makes sure that each text gives the same start from `now`, in the zone of `now`.
fn assert_start(
    texts: &[&str],
    now: impl Borrow<ZonedDateTime>,
    expected: impl Borrow<ZonedDateTime>,
) {
    let (now, expected) = (now.borrow(), expected.borrow());
    for text in texts {
        let start = parse_start(text, now)
            .unwrap_or_else(|error| panic!("`{text}` must be a start: {error}"));
        assert_eq!(start, *expected, "the start of `{text}` from {now}");
        assert_eq!(start.time_zone(), now.time_zone(), "the zone of `{text}`");
    }
}

/// Makes sure that each text gives the same end from `now`, in the zone of `now`.
fn assert_end(
    texts: &[&str],
    now: impl Borrow<ZonedDateTime>,
    expected: impl Borrow<ZonedDateTime>,
) {
    let (now, expected) = (now.borrow(), expected.borrow());
    for text in texts {
        let end =
            parse_end(text, now).unwrap_or_else(|error| panic!("`{text}` must be an end: {error}"));
        assert_eq!(end, *expected, "the end of `{text}` from {now}");
        assert_eq!(end.time_zone(), now.time_zone(), "the zone of `{text}`");
    }
}

/// The message of the refusal of `text`.
fn refusal(text: &str, now: &ZonedDateTime) -> String {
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
    assert_start(&["30m", "30 minutes"], &now, local(2026, 1, 30, 17, 9));
    assert_start(
        &["24h", "1d", "24 hours ago"],
        &now,
        local(2026, 1, 29, 17, 39),
    );
    assert_start(
        &["7d", "1w", "7 days", "last week"],
        &now,
        local(2026, 1, 23, 17, 39),
    );
    assert_start(
        &["2w", "2 weeks", "2 weeks ago"],
        &now,
        local(2026, 1, 16, 17, 39),
    );
}

/// The first three letters of `month` are also the first three of `monday`.
#[test]
fn a_month_goes_back_to_the_midnight_of_the_same_day() {
    assert_start(
        &["last month", "1 month ago", "1 month"],
        sunday_afternoon(),
        local(2026, 11, 20, 0, 0),
    );
    assert_start(
        &["3 months ago"],
        sunday_afternoon(),
        local(2026, 9, 20, 0, 0),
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

/// The full names of the weekdays and of the months.
const NAMES: [&str; 19] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// `last decade` was December 1, and `monkey` was a Monday, with no message.
#[test]
fn a_word_that_only_starts_as_a_name_is_refused() {
    assert_both_are_refused(&[
        "last decade",
        "1 decade ago",
        "1 dec ago",
        "monthly",
        "monkey",
    ]);
    let now = sunday_afternoon();
    for name in NAMES {
        let day = parse_end(name, &now).expect("a full name is an end");
        for length in 1..=name.len() {
            let short: String = name.chars().take(length).collect();
            if length < 3 {
                assert_both_are_refused(&[&short]);
            } else {
                assert_end(&[&short], &now, &day);
            }
            assert_both_are_refused(&[&format!("{short}x"), &format!("last {short}x")]);
        }
    }
}

/// Three letters or more of a weekday or of a month name it, and `weds` does too.
#[test]
fn a_short_name_is_the_weekday_or_the_month() {
    let wednesday = local(2026, 12, 16, 0, 0);
    assert_start(&["weds", "Weds"], sunday_afternoon(), &wednesday);
    assert_end(&["last weds"], sunday_afternoon(), &wednesday);
    assert_start(&["sept"], sunday_afternoon(), local(2026, 9, 1, 0, 0));
}

#[test]
fn a_date_ends_at_its_midnight() {
    assert_end(
        &["2026-12-01", "1 December 2026", "1/12/2026"],
        sunday_afternoon(),
        local(2026, 12, 1, 0, 0),
    );
    assert_end(
        &["2026-12-01T12:30:00", "2026-12-01 12:30:00"],
        sunday_afternoon(),
        local(2026, 12, 1, 12, 30),
    );
}

#[test]
fn an_end_goes_back_from_now() {
    let now = sunday_afternoon();
    assert_end(
        &["yesterday", "1 day ago", "24 hours ago"],
        &now,
        local(2026, 12, 19, 17, 39),
    );
    assert_end(&["2 weeks ago"], &now, local(2026, 12, 6, 17, 39));
    assert_end(&["3 months ago"], &now, local(2026, 9, 20, 0, 0));
    assert_end(&["yesterday 5pm"], &now, local(2026, 12, 19, 17, 0));
}

/// Some names of each unit that a count can have.
const UNITS: [&str; 10] = [
    "s", "m", "minutes", "h", "hours", "d", "w", "weeks", "months", "years",
];

/// `--end 7d` was 7 days after now, thus the report had no end and gave no message.
#[test]
fn a_count_with_no_ago_goes_back_as_for_the_start() {
    let now = sunday_afternoon();
    assert_end(&["7d", "1w", "7 days"], &now, local(2026, 12, 13, 17, 39));
    for unit in UNITS {
        let text = format!("2 {unit}");
        let start = parse_start(&text, &now).expect("a count and a unit are a start");
        assert_end(
            &[&text, &format!("2{unit}"), &format!("{text} ago")],
            &now,
            &start,
        );
    }
}

/// A count after one of these words, or before a clock time, names no time. A count
/// before a weekday or `yesterday` names none. Each of these ends was after now, but
/// `last yesterday` was one year ago.
#[test]
fn a_count_that_does_not_go_back_is_refused() {
    for unit in UNITS {
        for text in [
            format!("last 2 {unit}"),
            format!("next 2 {unit}"),
            format!("this 2{unit}"),
            format!("2 {unit} 5pm"),
        ] {
            assert_both_are_refused(&[&text]);
        }
    }
    assert_end(
        &["2 days ago 5pm"],
        sunday_afternoon(),
        local(2026, 12, 18, 17, 0),
    );
    let half_an_hour_ago = local(2026, 12, 20, 17, 9);
    assert_end(&["-30m"], sunday_afternoon(), &half_an_hour_ago);
    for name in NAMES.iter().take(7) {
        let short: String = name.chars().take(3).collect();
        assert_both_are_refused(&[&format!("2 {name}"), &format!("2 {short}")]);
    }
    assert_both_are_refused(&["3 mon", "2 weds", "2 yesterday", "last yesterday"]);
}

/// `interim` drops one word after a month, thus `may monday` was May 1.
#[test]
fn a_word_after_a_month_is_refused() {
    assert_both_are_refused(&["may monday", "4 july yesterday", "4 july week", "may june"]);
}

/// The README gives `last week` as a form of `--end`.
#[test]
fn the_last_week_ends_7_days_before_now() {
    assert_end(
        &["last week", "Last Week", " last week "],
        sunday_afternoon(),
        local(2026, 12, 13, 17, 39),
    );
}

/// A month goes back to a day and not to a clock time, as it does for `--start`.
#[test]
fn the_last_month_ends_one_calendar_month_before() {
    assert_end(
        &["last month"],
        sunday_afternoon(),
        local(2026, 11, 20, 0, 0),
    );
    assert_end(
        &["last month"],
        local(2026, 3, 31, 9, 0),
        local(2026, 2, 28, 0, 0),
    );
    assert_end(
        &["last year"],
        sunday_afternoon(),
        local(2025, 12, 20, 0, 0),
    );
}

#[test]
fn noon_and_midnight_are_on_the_day_that_the_text_names() {
    let now = sunday_afternoon();
    for text in ["2026-12-01 12pm", "2026-12-01 12 PM", "2026-12-01 12:00 pm"] {
        assert_start(&[text], &now, local(2026, 12, 1, 12, 0));
        assert_end(&[text], &now, local(2026, 12, 1, 12, 0));
    }
    for text in ["2026-12-01 12am", "2026-12-01 12 AM", "2026-12-01 12:00 am"] {
        assert_start(&[text], &now, local(2026, 12, 1, 0, 0));
        assert_end(&[text], &now, local(2026, 12, 1, 0, 0));
    }
}

#[test]
fn the_case_of_a_word_does_not_matter() {
    let five = local(2026, 12, 19, 17, 0);
    assert_end(
        &["Yesterday 5PM", "YESTERDAY 5 pm"],
        sunday_afternoon(),
        &five,
    );
    assert_start(&["yesterday 5PM"], sunday_afternoon(), &five);
}

/// `gitrdun --start monday --end friday` is an example of the README.
#[test]
fn a_weekday_ends_at_the_next_one() {
    assert_end(&["friday"], sunday_afternoon(), local(2026, 12, 25, 0, 0));
    assert_end(&["sunday"], sunday_afternoon(), local(2026, 12, 27, 0, 0));
}

/// `abs()` changed a start in the future to a start in the past, thus the report
/// gave the commits of a range that nobody asked for.
#[test]
fn a_start_in_the_future_is_refused() {
    for text in ["2027-01-15", "tomorrow", "next friday", "Next Friday"] {
        let message = refusal(text, &sunday_afternoon());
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
        let message = refusal(text, &sunday_afternoon());
        assert!(
            message.contains("--start"),
            "the refusal of `{text}` must tell what to write: {message}"
        );
    }
}

/// Makes sure that `--start` and `--end` refuse each text.
fn assert_both_are_refused(texts: &[&str]) {
    for text in texts {
        refusal(text, &sunday_afternoon());
    }
    assert_end_is_refused(texts);
}

/// A unit with no count is not a time, and no day has the hour 25.
#[test]
fn a_unit_with_no_count_and_an_hour_after_the_day_are_refused() {
    assert_both_are_refused(&["week", "days", "weekly", "week 5pm"]);
    assert_both_are_refused(&["2026-12-01 25:00", "2026-12-01 13pm", "2026-12-01 13:30pm"]);
}

/// `5pm yesterday` was today at 5:00 PM, and `may z` was a local time.
#[test]
fn a_text_with_a_part_that_has_no_effect_is_refused() {
    assert_both_are_refused(&["5pm yesterday", "5pm 6pm", "5:30 am 1/12/2026"]);
    assert_both_are_refused(&["2 weeks 5pm ago", "may z", "4 july z", "may +02:00"]);
    assert_both_are_refused(&["may -05:00", "4 july - 5pm", "-5:30"]);
}

/// The hour of the day that a clock text names, if a clock shows it.
fn hour_of_the_day(hour: i8, half: &str) -> Option<i8> {
    match half {
        "am" => (hour <= 12).then_some(hour % 12),
        "pm" => (hour <= 12).then_some(hour % 12 + 12),
        _ => (hour < 24).then_some(hour),
    }
}

/// `25 :00` was 1:00 AM of the next day, and `13am` was 1:00 PM.
#[test]
fn an_hour_that_no_clock_shows_is_refused_in_each_form() {
    let now = sunday_afternoon();
    for hour in 0..=30 {
        for (minutes, minute) in [
            ("", 0),
            (":30", 30),
            (" :30", 30),
            (": 30", 30),
            (".30", 30),
        ] {
            for (half, space) in [("", ""), ("am", ""), ("am", " "), ("pm", ""), ("pm", " ")] {
                if minutes.is_empty() && half.is_empty() {
                    continue;
                }
                let text = format!("2026-12-01 {hour}{minutes}{space}{half}");
                match hour_of_the_day(hour, half) {
                    Some(hour) => {
                        let expected = local(2026, 12, 1, hour, minute);
                        assert_end(&[&text], &now, &expected);
                        assert_start(&[&text], &now, &expected);
                    }
                    None => assert_both_are_refused(&[&text]),
                }
            }
        }
    }
    assert_both_are_refused(&["13pm yesterday", "may.13pm"]);
}

/// `this week` is a word for the current time, and no commit comes after it.
#[test]
fn a_start_of_this_week_is_refused() {
    for text in ["this week", "This  month"] {
        refusal(text, &sunday_afternoon());
    }
}

/// Makes sure that `--end` refuses each text.
fn assert_end_is_refused(texts: &[&str]) {
    for text in texts {
        assert!(
            parse_end(text, &sunday_afternoon()).is_err(),
            "the end `{text}` must be refused"
        );
    }
}

/// A calculation with one of these numbers does not fit in 32 bits.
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
        let message = refusal(text, &sunday_afternoon());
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

/// `interim` reads `00015` as two numbers, thus this text was May 1 at 5:30 AM.
#[test]
fn a_number_of_more_than_four_digits_is_refused() {
    assert_both_are_refused(&["may 00015:30"]);
}

/// The digits directly after a `.` are the fraction of a second.
#[test]
fn a_point_with_no_digit_after_it_is_refused() {
    let texts = ["2026-01-01T12:00:00.Z", "2026-01-01 12:00:00. 5"];
    for text in texts {
        let message = refusal(text, &sunday_afternoon());
        assert!(
            message.contains("--start"),
            "the refusal of `{text}` must tell what to write: {message}"
        );
    }
    assert_end_is_refused(&texts);
}

/// A cut of one of these words at a byte index panics.
#[test]
fn an_end_that_is_not_ascii_is_refused() {
    assert_end_is_refused(&["3 é€", "日本語"]);
}

/// The refusal of a large number does not reach a number at the limit, or the
/// digits of a fraction of a second.
#[test]
fn a_number_at_the_limit_and_a_long_fraction_are_read() {
    assert_end(
        &["604800 seconds ago"],
        sunday_afternoon(),
        local(2026, 12, 13, 17, 39),
    );
    let end = parse_end("2026-01-31T14:30:00.123456789Z", &sunday_afternoon());
    assert!(end.is_ok(), "the end must be read: {end:?}");
    let start = parse_start("2026-12-01T12:30:00.123456789", &sunday_afternoon());
    assert!(start.is_ok(), "the start must be read: {start:?}");
}

/// The words of the grammar of `interim`, and some texts near its limits.
///
/// `interim` 0.2.3 panics for `PM` and for a word of 16 letters, if a date and an
/// hour are before it.
const WORDS: [&str; 24] = [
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
    "T",
    "PM",
    "wednesdaywednesday",
];

/// The largest count of words in one text.
const MAX_WORDS: usize = 4;

/// A list of known texts missed a text that panics two times, thus this test reads
/// each combination of the words.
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
                let _ = parse_start(text, &now);
                let _ = parse_end(text, &now);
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

/// Some words of a date and of a clock time, each one with its kind.
const KINDS: [(&str, &str); 15] = [
    ("2026-12-01", "date"),
    ("1/12/2026", "date"),
    ("2", "number"),
    ("may", "month"),
    ("mon", "weekday"),
    ("weds", "weekday"),
    ("yesterday", "day"),
    ("last", "direction"),
    ("week", "unit"),
    ("ago", "ago"),
    ("5:30", "clock"),
    ("5pm", "clock half"),
    ("pm", "half"),
    ("z", "offset"),
    ("+02:00", "offset"),
];

/// The forms of a date, as the kinds of its words. The empty form is today.
const DATE_FORMS: [&str; 19] = [
    "",
    "date",
    "day",
    "weekday",
    "month",
    "month number",
    "number",
    "number month",
    "number month number",
    "number unit",
    "number unit ago",
    "direction date",
    "direction weekday",
    "direction unit",
    "direction month",
    "direction month number",
    "direction number month",
    "direction number month number",
    "direction number unit ago",
];

/// The forms of a clock time, which can come after each form of a date.
const CLOCK_FORMS: [&str; 7] = [
    "",
    "clock",
    "clock half",
    "clock offset",
    "clock half offset",
    "number half",
    "number half offset",
];

/// `interim` gives no message for a word in a wrong place, and lists of known bad
/// texts missed some of them. Thus this test reads each combination of the words.
#[test]
fn each_text_that_is_read_has_a_known_form() {
    let now = sunday_afternoon();
    let known: HashSet<String> = DATE_FORMS
        .iter()
        .flat_map(|date| {
            CLOCK_FORMS
                .iter()
                .map(move |clock| format!("{date} {clock}").trim().to_owned())
        })
        .collect();
    let mut texts = vec![(String::new(), String::new())];
    let mut unknown = Vec::new();
    for _ in 0..MAX_WORDS {
        texts = texts
            .iter()
            .flat_map(|(text, kinds)| {
                KINDS.iter().map(move |(word, kind)| {
                    (
                        format!("{text} {word}").trim_start().to_owned(),
                        format!("{kinds} {kind}").trim_start().to_owned(),
                    )
                })
            })
            .collect();
        for (text, kinds) in &texts {
            let is_read = parse_start(text, &now).is_ok() || parse_end(text, &now).is_ok();
            if is_read && !known.contains(kinds) {
                unknown.push(text.clone());
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "{} texts are read but have no known form, for example: {:?}",
        unknown.len(),
        unknown.iter().take(20).collect::<Vec<_>>()
    );
}

/// The variable that tells a test that it runs as the child in a stated time zone.
#[cfg(unix)]
const ZONE_CHILD: &str = "GITRDUN_ZONE_CHILD";

/// Runs `body` with `zone` as the local time zone.
///
/// The time zone belongs to the process, thus the body runs in a child. `test` is
/// the full path of the test that calls this function.
#[cfg(unix)]
fn in_zone(zone: &str, test: &str, body: impl FnOnce()) {
    if std::env::var_os(ZONE_CHILD).is_some() {
        body();
        child_ran();
        return;
    }
    let outcome = run_child_half(test, |child| {
        child.env(ZONE_CHILD, "1").env("TZ", zone);
    });
    if let Err(report) = outcome {
        panic!("{report}");
    }
}

/// Runs `body` with New York as the local time zone, as [`in_zone`] does.
#[cfg(unix)]
fn in_new_york(test: &str, body: impl FnOnce()) {
    in_zone("America/New_York", test, body);
}

/// On March 8, 2026, the clocks of New York go from 2:00 AM to 3:00 AM, and on
/// November 1 they go from 2:00 AM back to 1:00 AM.
#[test]
#[cfg(unix)]
fn a_day_is_24_hours_when_the_clocks_change() {
    in_new_york("start::a_day_is_24_hours_when_the_clocks_change", || {
        let now = local(2026, 3, 8, 12, 0);
        for (text, hours) in [
            ("yesterday", 24),
            ("last week", 168),
            ("2 days ago", 48),
            ("1 week ago", 168),
        ] {
            assert_end(&[text], &now, &now - SignedDuration::from_hours(hours));
        }
        assert_start(
            &["2 days ago", "2d"],
            &now,
            &now - SignedDuration::from_hours(48),
        );

        let second_half_past_one = local(2026, 11, 1, 0, 30) + SignedDuration::from_hours(2);
        assert_end(&["now"], &second_half_past_one, &second_half_past_one);
    });
}

/// The end was the current time for each of these texts, with no message. For a time
/// that comes two times, the end is the second one, thus no commit is lost.
#[test]
#[cfg(unix)]
fn a_clock_time_that_comes_two_times_or_never_is_not_now() {
    in_new_york(
        "start::a_clock_time_that_comes_two_times_or_never_is_not_now",
        || {
            let now = local(2026, 12, 20, 17, 39);
            let second_half_past_one = local(2026, 11, 1, 0, 30) + SignedDuration::from_hours(2);
            assert_end(&["2026-11-01T01:30:00"], &now, &second_half_past_one);
            assert!(
                parse_end("2026-03-08T02:30:00", &now).is_err(),
                "the clocks of New York never showed this time"
            );
        },
    );
}

/// `--start` took the second 1:30 AM, thus the report lost the commits of one hour.
#[test]
#[cfg(unix)]
fn a_start_that_comes_two_times_is_the_first_one() {
    in_new_york(
        "start::a_start_that_comes_two_times_is_the_first_one",
        || {
            let now = local(2026, 12, 20, 17, 39);
            let first = local(2026, 11, 1, 0, 30) + SignedDuration::from_hours(1);
            let second = &first + SignedDuration::from_hours(1);
            let texts = [
                "2026-11-01T01:30:00",
                "2026-11-01 1:30am",
                "2026-11-01 1.30",
            ];
            assert_start(&texts, &now, &first);
            assert_end(&texts, &now, &second);

            // The clocks show 2:00 AM one time, one hour after the second 1:00 AM.
            let two = &second + SignedDuration::from_mins(30);
            assert_start(&["2026-11-01T02:00:00"], &now, &two);
            assert_end(&["2026-11-01T02:00:00"], &now, &two);

            // The offset names one of the two.
            for (texts, instant) in [
                (["2026-11-01T01:30:00-04:00", "2026-11-01 05:30Z"], &first),
                (["2026-11-01T01:30:00-05:00", "2026-11-01 06:30Z"], &second),
            ] {
                assert_start(&texts, &now, instant);
                assert_end(&texts, &now, instant);
            }
            assert_end(&["-30m"], &second, &second - SignedDuration::from_mins(30));
        },
    );
}

/// The clocks of New York never showed 2:30 AM on March 8, 2026, but UTC did.
#[test]
#[cfg(unix)]
fn a_utc_time_with_digits_that_the_local_clocks_skip_is_read() {
    in_new_york(
        "start::a_utc_time_with_digits_that_the_local_clocks_skip_is_read",
        || {
            let now = local(2026, 12, 20, 17, 39);
            let texts = ["2026-03-08T02:30:00Z", "2026-03-08T04:30:00+02:00"];
            let evening = local(2026, 3, 7, 21, 30);
            assert_start(&texts, &now, &evening);
            assert_end(&texts, &now, &evening);
        },
    );
}

/// `interim` reads `+02` as 2 minutes, and it ignores all text after `pm`. Each
/// time was wrong, with no message. The body runs in New York, because a wrong
/// read can be correct by accident in UTC.
#[test]
#[cfg(unix)]
fn an_offset_is_the_same_in_each_form() {
    in_new_york("start::an_offset_is_the_same_in_each_form", || {
        let now = local(2026, 12, 20, 17, 39);
        let east = [
            "2026-12-01 14:30:00+02",
            "2026-12-01 14:30:00 +02",
            "2026-12-01 14:30:00+0200",
            "2026-12-01 14:30:00+02:00",
            "2026-12-01 2:30 PM +0200",
        ];
        assert_start(&east, &now, local(2026, 12, 1, 7, 30));
        assert_end(&east, &now, local(2026, 12, 1, 7, 30));
        let west = [
            "2026-12-01 14:30:00-05",
            "2026-12-01 14:30:00-0500",
            "2026-12-01T14:30:00-05:00",
            "2026-12-01 14:30-05",
            "2026-12-01 2:30 PM -0500",
        ];
        assert_start(&west, &now, local(2026, 12, 1, 14, 30));
        assert_end(&west, &now, local(2026, 12, 1, 14, 30));

        // The last text has no offset: its `-12-01` comes before no clock time.
        assert_both_are_refused(&[
            "2026-12-01 14:30:00+2",
            "2026-12-01 14:30:00+25:00",
            "2026-12-01 14:30:00+02:60",
            "2:30pm 2026-12-01",
        ]);
    });
}

/// The clocks of the Azores change at midnight. On October 25, 2026, 12:00 AM comes
/// two times, and March 29 starts at 1:00 AM.
#[test]
#[cfg(unix)]
fn a_date_with_no_time_is_the_first_moment_of_its_day() {
    in_zone(
        "Atlantic/Azores",
        "start::a_date_with_no_time_is_the_first_moment_of_its_day",
        || {
            let first_midnight = local(2026, 10, 24, 23, 0) + SignedDuration::from_hours(1);
            let now = local(2026, 10, 25, 12, 0);
            assert_start(&["2026-10-25", "today", "sunday"], &now, &first_midnight);
            assert_end(&["2026-10-25", "25 october"], &now, &first_midnight);

            let march = local(2026, 3, 29, 1, 0);
            assert_start(&["2026-03-29", "29 march"], &now, &march);
            assert_end(&["2026-03-29"], &now, &march);
        },
    );
}

/// The clocks of Samoa went from the end of December 29, 2011, to 12:00 AM of
/// December 31. A start on the next day is a wrong day, with no message.
#[test]
#[cfg(unix)]
fn a_day_that_the_clocks_skip_is_refused() {
    in_zone(
        "Pacific/Apia",
        "start::a_day_that_the_clocks_skip_is_refused",
        || {
            let now = local(2012, 1, 30, 12, 0);
            for text in ["2011-12-30", "2011-12-30T12:00:00", "1 month ago"] {
                assert!(parse_start(text, &now).is_err(), "{text}");
            }
            assert!(parse_end("2011-12-30", &now).is_err());
            assert_start(&["2011-12-31"], &now, local(2011, 12, 31, 0, 0));
        },
    );
}

#[test]
fn the_refusal_of_an_end_tells_what_to_write() {
    let message = parse_end("invalid", &sunday_afternoon())
        .expect_err("the text is not a time")
        .to_string();
    assert!(
        message.contains("`invalid`") && message.contains("--end 2026-01-31"),
        "{message}"
    );
}
