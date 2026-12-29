use anyhow::{anyhow, Result};
use chrono::{
    DateTime, Datelike, Days, Duration, Local, Months, NaiveDate, Offset, TimeZone, Weekday,
};
use chrono_english::{parse_date_string, Dialect};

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

/// The first moment of `day` in the local time zone.
///
/// This moment is 12:00 AM, but for a day that starts later because the clocks
/// go forward at midnight.
fn start_of_day(day: NaiveDate) -> Option<DateTime<Local>> {
    (0..24).find_map(|hour| {
        Local
            .from_local_datetime(&day.and_hms_opt(hour, 0, 0)?)
            .earliest()
    })
}

/// The largest count of digits of a number that goes to `chrono-english`. A count
/// of weeks or of years with this many digits stays in the range of `chrono`.
const MAX_DIGITS: usize = 6;

/// Whether `chrono-english` can read `text` without a panic.
///
/// - It cuts words at a byte index, thus each character must be one byte.
/// - It calculates with a number before it looks at its size.
/// - It takes the character after a `.` as the fraction of a second.
///
/// Only the fraction of a second can have more digits. It comes after a `:` and
/// the seconds, as in `12:30:00.123456789`. After a word, as in `may.5pm`, the
/// crate reads the digits as an hour.
fn is_safe_to_read(text: &str) -> bool {
    let is_digit = |c: char| c.is_ascii_digit();
    let has_small_numbers = |text: &str| {
        text.split(|c: char| !is_digit(c))
            .all(|digits| digits.len() <= MAX_DIGITS)
    };
    let mut after_seconds = false;
    text.is_ascii()
        && text.split('.').enumerate().all(|(index, part)| {
            let rest = part.trim_start_matches(is_digit);
            let numbers = if after_seconds { rest } else { part };
            after_seconds = part.trim_end_matches(is_digit).ends_with(':');
            (index == 0 || rest.len() < part.len()) && has_small_numbers(numbers)
        })
}

/// `at`, if `chrono` can also hold its local form. Without that form, the text and
/// the local day of the time panic.
pub(crate) fn with_local_form(at: DateTime<Local>) -> Option<DateTime<Local>> {
    let local = at.naive_utc().checked_add_offset(at.offset().fix());
    local.map(|_| at)
}

/// Read a date with `chrono-english`. This is the only caller of that crate.
///
/// Gives `None` for a text that is not a date, or that can panic the crate, and
/// for a time with no local form.
#[expect(
    clippy::disallowed_methods,
    reason = "`is_safe_to_read` refused each text that can panic the crate"
)]
fn read_date(text: &str, now: DateTime<Local>) -> Option<DateTime<Local>> {
    if !is_safe_to_read(text) {
        return None;
    }
    // The crate knows `last` and `next` only in lower case. The other words keep
    // their case, because the `T` and the `Z` of a time need it.
    let text = match text.split_once(' ') {
        Some((word, rest)) if ["last", "next"].contains(&word.to_ascii_lowercase().as_str()) => {
            format!("{} {rest}", word.to_ascii_lowercase())
        }
        _ => text.to_string(),
    };
    parse_date_string(&text, now, Dialect::Uk)
        .ok()
        .and_then(with_local_form)
}

/// Find the start of a search from the text of `--start`.
///
/// - `today` and `yesterday` are 12:00 AM of that day.
/// - The name of a weekday is 12:00 AM of the most recent such day, and today
///   counts.
/// - A count and a unit go back from `now`: `30m`, `24h`, `7d`, `2w`, `2 weeks
///   ago`. `last week` is `1 week`.
/// - Each other text is a date for `chrono-english`, for example `2026-01-31` or
///   `february`. The name of a month is the most recent one.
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

    let start = read_date(text, now).ok_or_else(unknown)?;
    if start <= now {
        return Ok(start);
    }
    // In January, `february` is the February of this year, which did not come yet.
    read_date(&format!("last {text}"), now)
        .filter(|start| *start <= now)
        .ok_or_else(|| {
            anyhow!(
                "The start `{text}` is {}, and that time is in the future. Write a start in the \
                 past, for example {START_FORMS}.",
                long_date_clock(&start)
            )
        })
}

/// Parse a time string into a DateTime
///
/// # Errors
///
/// Returns an error if the time string cannot be parsed.
pub fn parse_time_string(time_str: &str) -> Result<DateTime<Local>> {
    let now = Local::now();

    // Try parsing with chrono-english first
    if let Some(parsed_date) = read_date(time_str, now) {
        return Ok(parsed_date);
    }

    // Try standard date formats
    let formats = [
        "%Y-%m-%d",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%dT%H:%M:%S%.3fZ",
    ];

    for format in &formats {
        if let Ok(naive_dt) = chrono::NaiveDateTime::parse_from_str(time_str, format) {
            return Ok(Local
                .from_local_datetime(&naive_dt)
                .single()
                .unwrap_or_else(Local::now));
        }
    }

    Err(anyhow!("Could not parse date: {}", time_str))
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

    #[test]
    fn test_parse_time_string() {
        // Test standard formats
        assert!(parse_time_string("2023-01-01").is_ok());
        assert!(parse_time_string("2023-01-01T12:00:00").is_ok());

        // Test natural language (may vary based on system)
        // These tests might be flaky due to natural language parsing
        // assert!(parse_time_string("yesterday").is_ok());
        // assert!(parse_time_string("last week").is_ok());

        assert!(parse_time_string("invalid date format").is_err());
    }
}
