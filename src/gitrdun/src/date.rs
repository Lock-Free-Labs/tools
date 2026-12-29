use anyhow::{anyhow, Result};
use chrono::format::{parse, Parsed, StrftimeItems};
use chrono::{
    DateTime, Datelike, Days, Duration, FixedOffset, Local, Months, NaiveDate, NaiveDateTime,
    Offset, TimeZone, Weekday,
};
use interim::{parse_date_string, parse_duration, Dialect, Interval};

/// Format a local time for a person, for example
/// `Thursday, December 03, 2026 at 3:45 PM`.
#[must_use]
pub fn long_date_clock(at: &DateTime<Local>) -> String {
    format!(
        "{} at {}",
        at.date_naive().format("%A, %B %d, %Y"),
        clocktext::clock(at, &Local)
    )
}

/// The forms of a start that the error messages name.
const START_FORMS: &str = "`--start 7d`, `--start monday`, or `--start 2026-01-31`";

/// The forms of an end that the error message names.
const END_FORMS: &str = "`--end yesterday`, `--end 'last week'`, or `--end 2026-01-31`";

/// How far one unit of a start such as `2 weeks` goes back.
enum Unit {
    /// A number of seconds.
    Seconds(i64),
    /// A number of calendar months, which do not all have the same length.
    Months(u32),
}

impl Unit {
    /// The unit that `name` names, in lower case.
    fn from_name(name: &str) -> Option<Self> {
        const MINUTE: i64 = 60;
        const HOUR: i64 = 60 * MINUTE;
        const DAY: i64 = 24 * HOUR;
        Some(match name {
            "s" | "sec" | "secs" | "second" | "seconds" => Self::Seconds(1),
            "m" | "min" | "mins" | "minute" | "minutes" => Self::Seconds(MINUTE),
            "h" | "hour" | "hours" => Self::Seconds(HOUR),
            "d" | "day" | "days" => Self::Seconds(DAY),
            "w" | "week" | "weeks" => Self::Seconds(7 * DAY),
            "month" | "months" => Self::Months(1),
            "y" | "year" | "years" => Self::Months(12),
            _ => return None,
        })
    }

    /// Go back `count` of this unit from `now`.
    ///
    /// Months go back to the start of the day. Gives `None` when the result is
    /// not a time that `chrono` can hold.
    fn go_back(&self, count: u32, now: DateTime<Local>) -> Option<DateTime<Local>> {
        match self {
            Self::Seconds(seconds) => {
                let seconds = seconds.checked_mul(i64::from(count))?;
                with_local_form(now.checked_sub_signed(Duration::try_seconds(seconds)?)?)
            }
            Self::Months(months) => {
                let months = Months::new(months.checked_mul(count)?);
                start_of_day(now.date_naive().checked_sub_months(months)?)
            }
        }
    }
}

/// Read a count and its unit, for example `7d`, `2 weeks`, `2 weeks ago`, or
/// `last week`. The text is in lower case.
fn count_and_unit(text: &str) -> Option<(u32, Unit)> {
    if let Some(name) = text.strip_prefix("last ") {
        return Some((1, Unit::from_name(name.trim_start())?));
    }
    let text = text.strip_suffix(" ago").unwrap_or(text);
    let (digits, name) = text.split_at(text.find(|c: char| !c.is_ascii_digit())?);
    Some((digits.parse().ok()?, Unit::from_name(name.trim())?))
}

/// The first and the last instant at which the local clocks show `clock`.
///
/// The two are not the same when the clocks go back over `clock`. Gives `None` when
/// the clocks skip `clock`.
///
/// `Local.from_local_datetime` of `chrono` 0.4.46 gives the second instant as the
/// `earliest`, and it also gives an instant that shows a different clock time. Thus
/// this function takes the offset of the day before and of the day after, and keeps
/// each instant that shows `clock`.
fn instants_of(clock: NaiveDateTime) -> Option<(DateTime<Local>, DateTime<Local>)> {
    let instants = [Duration::days(-1), Duration::days(1)]
        .into_iter()
        .filter_map(|distance| {
            let near = Local.from_utc_datetime(&clock.checked_add_signed(distance)?);
            let at = Local.from_utc_datetime(&clock.checked_sub_offset(near.offset().fix())?);
            (at.naive_local() == clock).then_some(at)
        });
    Some((instants.clone().min()?, instants.max()?))
}

/// The first moment of `day` in the local time zone.
///
/// This moment is 12:00 AM, but for a day that starts later because the clocks
/// go forward at midnight.
fn start_of_day(day: NaiveDate) -> Option<DateTime<Local>> {
    (0..24).find_map(|hour| Some(instants_of(day.and_hms_opt(hour, 0, 0)?)?.0))
}

/// The largest count of digits of a number of a date, which is a year.
const MAX_DIGITS: usize = 4;

/// The words that `interim` knows, but not the units, the weekdays, and the months.
const WORDS: [&str; 11] = [
    "ago",
    "am",
    "last",
    "next",
    "now",
    "pm",
    "this",
    "today",
    "tomorrow",
    "yesterday",
    "z",
];

/// The full names of the weekdays.
const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// The full names of the months.
const MONTHS: [&str; 12] = [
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

/// The smallest count of letters that names a weekday or a month.
const MIN_NAME_LETTERS: usize = 3;

/// True if `word` is three letters or more from the start of one of `names`.
fn is_name(word: &str, names: &[&str]) -> bool {
    word.len() >= MIN_NAME_LETTERS && names.iter().any(|name| name.starts_with(word))
}

/// `word` as `interim` must get it, or `None` if it is not a word of a date.
///
/// Three letters or more from the start of a weekday or of a month name it, and so
/// does `weds`. `word` is in lower case.
fn known_word(word: &str) -> Option<&str> {
    if word == "weds" {
        return Some("wed");
    }
    let is_name = is_name(word, &WEEKDAYS) || is_name(word, &MONTHS);
    (is_name || WORDS.contains(&word) || Unit::from_name(word).is_some()).then_some(word)
}

/// True if `word` can come after `before`, the text in front of it with no space at
/// its end.
///
/// `ago`, `am`, `pm` and `z` have their own checks in `readable`.
fn can_follow(word: &str, before: &str) -> bool {
    let is_first = before.is_empty();
    let has_direction = ["last", "next", "this"].contains(&before);
    let has_number = before.ends_with(|c: char| c.is_ascii_digit());
    if Unit::from_name(word).is_some() {
        has_direction || has_number
    } else if is_name(word, &MONTHS) {
        is_first || has_direction || has_number
    } else if is_name(word, &WEEKDAYS) {
        is_first || has_direction
    } else {
        is_first || ["ago", "am", "pm", "z"].contains(&word)
    }
}

/// The offset from UTC that `text` names, for example `z`, `+02`, `+0200`, or
/// `+02:00`.
///
/// Gives `None` for each other text, also for text after the offset, and for an
/// offset of 24 hours or more.
fn offset_from_utc(text: &str) -> Option<FixedOffset> {
    let mut parsed = Parsed::new();
    parse(&mut parsed, text, StrftimeItems::new("%#z")).ok()?;
    parsed.to_fixed_offset().ok()
}

/// `text` in a form that `interim` reads correctly, and the offset from UTC that
/// ends it. Gives `None` if it is not a date.
///
/// `interim` 0.2.3 has these defects, thus no text goes to it as it is:
///
/// - After a date, an hour with `PM` in upper case or with a word of 16 letters
///   causes a panic.
/// - After a date, `12pm` is the next day, and `12am` is noon. The two are correct
///   with their minutes, as in `12:00 pm`.
/// - An hour after 23 is an hour of the next day, and `13am` is 1:00 PM.
/// - A number of more than four digits is two numbers, thus `may 00015:30` is May 1
///   at 5:30 AM.
/// - An offset of two digits is minutes, thus `+02` is 2 minutes.
/// - All text after `am` or `pm` has no effect, and a `z` or a `-` after a month has
///   none.
/// - A space can come between a point and its fraction of a second.
/// - After a number, two letters are sufficient for a unit. Thus `weds` is a week,
///   `3 mon` is 3 months after now, and `last yesterday` is one year ago.
/// - One word after a month has no effect, thus `may monday` is May 1.
/// - A unit with no count is the current time.
/// - `ago` after a date has no effect.
/// - A count with no `ago` and no `-` goes forward, thus `last 2 weeks` is 2 weeks
///   after now.
///
/// `interim` never gets an offset: this function cuts it off the clock time, and
/// refuses it after a date.
fn readable(text: &str) -> Option<(String, Option<FixedOffset>)> {
    let is_digit = |c: char| c.is_ascii_digit();
    let text: Vec<char> = text.trim().to_ascii_lowercase().chars().collect();
    let mut readable = String::new();
    let mut count_goes_forward = false;
    for run in text.chunk_by(|a, b| a.is_ascii_alphabetic() == b.is_ascii_alphabetic()) {
        let run: String = run.iter().collect();
        if !run.starts_with(|c: char| c.is_ascii_alphabetic()) {
            readable.push_str(&run);
            continue;
        }
        if run == "t" {
            // The separator of `2026-01-31T14:30`.
            readable.push(' ');
            continue;
        }
        let word = known_word(&run)?;
        if !can_follow(word, readable.trim_end()) {
            return None;
        }
        if Unit::from_name(word).is_some() {
            let before = readable.trim_end();
            let sign = before.trim_end_matches(is_digit);
            count_goes_forward = sign.len() < before.len() && !sign.trim_end().ends_with('-');
        } else if word == "ago" {
            if !count_goes_forward {
                return None;
            }
            count_goes_forward = false;
        }
        if ["am", "pm"].contains(&word) {
            let before = readable.trim_end().trim_end_matches(is_digit);
            if !before.ends_with([':', '.']) {
                readable.truncate(readable.trim_end().len());
                readable.push_str(":00 ");
            }
        }
        readable.push_str(word);
    }

    // The `-` of a date comes before the clock time, thus it is no offset.
    let clock = readable.find([':', '.']).unwrap_or(readable.len());
    let offset = match readable.split_at(clock).1.find(['+', '-', 'z']) {
        Some(at) => Some(offset_from_utc(&readable.split_off(clock + at))?),
        None => None,
    };

    let has_text_after = |half| {
        let parts = readable.split_once(half);
        parts.is_some_and(|(_, after)| !after.trim().is_empty())
    };
    if readable.contains(['+', 'z']) || has_text_after("am") || has_text_after("pm") {
        return None;
    }

    // Each clock time has a colon or a point here, also `5pm`.
    let has_half = ["am", "pm"].iter().any(|half| readable.contains(half));
    let last_hour = if has_half { 12 } else { 23 };
    let hour_fits = readable.split_once([':', '.']).is_none_or(|(before, _)| {
        let before = before.trim_end();
        let (date, hour) = before.split_at(before.trim_end_matches(is_digit).len());
        let hour = hour.parse::<u32>();
        hour.is_ok_and(|hour| hour <= last_hour) && !date.trim_end().ends_with('-')
    });

    // Only the fraction of a second comes after a point.
    let numbers_fit = |text: &str| {
        text.split(|c| !is_digit(c))
            .all(|digits| digits.len() <= MAX_DIGITS)
    };
    let mut parts = readable.split('.');
    let parts_fit = parts.next().is_some_and(numbers_fit)
        && parts.all(|part| {
            part.starts_with(is_digit) && numbers_fit(part.trim_start_matches(is_digit))
        });

    (hour_fits && parts_fit && !count_goes_forward).then_some((readable, offset))
}

/// `at`, if `chrono` can also hold its local form. Without that form, the text and
/// the local day of the time panic.
pub(crate) fn with_local_form(at: DateTime<Local>) -> Option<DateTime<Local>> {
    let local = at.naive_utc().checked_add_offset(at.offset().fix());
    local.map(|_| at)
}

/// The first and the last instant that `text` names. The two are not the same only
/// for a clock time that comes two times.
///
/// Gives `None` for a text that is not a date, and for a clock time that the local
/// clocks skip. This is the only caller of `interim`.
#[expect(
    clippy::disallowed_methods,
    reason = "`readable` gives only a text that `interim` reads correctly"
)]
fn read_date(text: &str, now: DateTime<Local>) -> Option<(DateTime<Local>, DateTime<Local>)> {
    let (text, offset) = readable(text)?;
    let one = |at| (at, at);
    match parse_duration(&text) {
        // A day is 24 hours, as for `--start 7d`. `interim` goes back to the same
        // clock time, which is not 24 hours when the clocks change.
        Ok(Interval::Days(days)) => {
            return now.checked_add_signed(Duration::days(days.into())).map(one);
        }
        Ok(Interval::Seconds(seconds)) => {
            return now
                .checked_add_signed(Duration::seconds(seconds.into()))
                .map(one);
        }
        _ => {}
    }

    // The clocks of UTC skip no time, thus `interim` reads the digits as they are.
    let digits = parse_date_string(&text, now.naive_local().and_utc(), Dialect::Uk).ok()?;
    let clock = digits.naive_utc();
    match offset {
        // An offset names one instant.
        Some(offset) => {
            let at = offset.from_local_datetime(&clock).single()?;
            Some(one(at.with_timezone(&Local)))
        }
        None if text.contains([':', '.']) => instants_of(clock),
        None => start_of_day(clock.date()).map(one),
    }
}

/// Find the start of a search from the text of `--start`.
///
/// - `today` and `yesterday` are 12:00 AM of that day.
/// - The name of a weekday is 12:00 AM of the most recent such day, and today
///   counts.
/// - A count and a unit go back from `now`: `30m`, `24h`, `7d`, `2w`, `2 weeks
///   ago`. `last week` is `1 week`. A count of months or years, and `last month`,
///   start at 12:00 AM of the same day of that month.
/// - Each other text is a date for `interim`, for example `2026-01-31` or
///   `february`. The name of a month is the most recent one. A clock time that
///   comes two times is the first one.
///
/// # Errors
///
/// Returns an error if the text has none of these forms, or if it names a time
/// after `now`. The message gives the forms that work.
pub fn parse_start(text: &str, now: DateTime<Local>) -> Result<DateTime<Local>> {
    let unknown =
        || anyhow!("Could not read the start `{text}`. Write, for example, {START_FORMS}.");

    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let today = now.date_naive();

    let day = match (lower.as_str(), lower.parse::<Weekday>()) {
        ("today", _) => Some(today),
        ("yesterday", _) => today.pred_opt(),
        (_, Ok(weekday)) => {
            today.checked_sub_days(Days::new(today.weekday().days_since(weekday).into()))
        }
        _ => None,
    };
    if let Some(day) = day {
        return start_of_day(day).ok_or_else(unknown);
    }

    if let Some((count, unit)) = count_and_unit(&lower) {
        return unit.go_back(count, now).ok_or_else(unknown);
    }

    // `this week` is the current time for `interim`, and no commit comes after it.
    if let Some(("this", name)) = lower.split_once(' ') {
        if Unit::from_name(name.trim_start()).is_some() {
            return Err(unknown());
        }
    }

    let (start, _) = read_date(text, now).ok_or_else(unknown)?;
    if start <= now {
        return Ok(start);
    }
    // In January, `february` is the February of this year, which did not come yet.
    read_date(&format!("last {text}"), now)
        .map(|(start, _)| start)
        .filter(|start| *start <= now)
        .ok_or_else(|| {
            anyhow!(
                "The start `{text}` is {}, and that time is in the future. Write a start in the \
                 past, for example {START_FORMS}.",
                long_date_clock(&start)
            )
        })
}

/// Find the end of a search from the text of `--end`.
///
/// `yesterday`, `last week`, and a count such as `7d` or `2 weeks ago` go back from
/// `now`. `last month` is 12:00 AM of the same day of that month. A date with no
/// time is 12:00 AM of that day. A clock time that comes two times is the second
/// one. A weekday is the next one.
///
/// # Errors
///
/// Returns an error if the text is not a time. The message gives the forms that
/// work.
pub fn parse_end(text: &str, now: DateTime<Local>) -> Result<DateTime<Local>> {
    match count_and_unit(&text.trim().to_ascii_lowercase()) {
        Some((count, unit)) => unit.go_back(count, now),
        None => read_date(text, now).map(|(_, end)| end),
    }
    .ok_or_else(|| anyhow!("Could not read the end `{text}`. Write, for example, {END_FORMS}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_date_clock_writes_the_day_and_a_12_hour_clock_with_one_space() {
        let at = Local
            .with_ymd_and_hms(2026, 12, 3, 15, 45, 0)
            .single()
            .expect("a local time that exists in each zone");
        assert_eq!(
            long_date_clock(&at),
            "Thursday, December 03, 2026 at 3:45 PM"
        );
        let morning = Local
            .with_ymd_and_hms(2026, 12, 3, 0, 5, 0)
            .single()
            .expect("a local time that exists in each zone");
        assert_eq!(
            long_date_clock(&morning),
            "Thursday, December 03, 2026 at 12:05 AM"
        );
    }
}
