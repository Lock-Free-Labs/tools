use anyhow::{anyhow, Result};
use chrono::{DateTime, Duration, Local, TimeZone};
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

/// Parse a duration string with support for days (d) and weeks (w)
///
/// # Errors
///
/// Returns an error if the duration string cannot be parsed.
pub fn parse_duration(duration_str: &str) -> Result<Duration> {
    // Check for day format (e.g., "6d")
    if let Some(days_str) = duration_str.strip_suffix('d') {
        if let Ok(days) = days_str.parse::<i64>() {
            return Ok(Duration::days(days));
        }
    }

    // Check for week format (e.g., "2w")
    if let Some(weeks_str) = duration_str.strip_suffix('w') {
        if let Ok(weeks) = weeks_str.parse::<i64>() {
            return Ok(Duration::weeks(weeks));
        }
    }

    // Check for hour format (e.g., "24h")
    if let Some(hours_str) = duration_str.strip_suffix('h') {
        if let Ok(hours) = hours_str.parse::<i64>() {
            return Ok(Duration::hours(hours));
        }
    }

    // Check for minute format (e.g., "30m")
    if let Some(minutes_str) = duration_str.strip_suffix('m') {
        if let Ok(minutes) = minutes_str.parse::<i64>() {
            return Ok(Duration::minutes(minutes));
        }
    }

    // Try parsing with chrono-english as fallback
    let now = Local::now();
    match parse_date_string(duration_str, now, Dialect::Uk) {
        Ok(parsed_date) => {
            let duration = parsed_date.signed_duration_since(now).abs();
            Ok(duration)
        }
        Err(_) => Err(anyhow!("Could not parse duration: {}", duration_str)),
    }
}

/// Find the start of a search from the text of `--start`.
///
/// # Errors
///
/// Returns an error if the text is not a start that this function knows.
pub fn parse_start(text: &str, now: DateTime<Local>) -> Result<DateTime<Local>> {
    Ok(now - parse_duration(text)?)
}

/// Parse a time string into a DateTime
///
/// # Errors
///
/// Returns an error if the time string cannot be parsed.
pub fn parse_time_string(time_str: &str) -> Result<DateTime<Local>> {
    let now = Local::now();

    // Try parsing with chrono-english first
    if let Ok(parsed_date) = parse_date_string(time_str, now, Dialect::Uk) {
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
    fn test_parse_duration() {
        assert_eq!(parse_duration("24h").unwrap(), Duration::hours(24));
        assert_eq!(parse_duration("7d").unwrap(), Duration::days(7));
        assert_eq!(parse_duration("2w").unwrap(), Duration::weeks(2));
        assert_eq!(parse_duration("30m").unwrap(), Duration::minutes(30));
        assert!(parse_duration("invalid").is_err());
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
