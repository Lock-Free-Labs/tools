use buildinfo::version_string;
use clap::Parser;
use crossterm::event::{self, Event, KeyCode};
use jiff::{civil, tz::TimeZone, SignedDuration, Timestamp, ZonedDateTime};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders, Paragraph},
    Frame, Terminal,
};
use std::{
    error::Error,
    io,
    process::exit,
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(name = "runat")]
#[command(version = version_string!())]
#[command(about = "Run a command at a specified time")]
struct Cli {
    /// Target time in various formats (RFC3339, YYYY-MM-DD HH:MM:SS, HH:MM, etc.)
    time: String,

    /// Command to run
    command: Vec<String>,
}

/// Gives the present time in the zone of the reader.
///
/// `ZonedDateTime::now` of `jiff` is not correct here, because it gives UTC for a
/// `TZ` value that `jiff` cannot read.
fn now() -> ZonedDateTime {
    Timestamp::now().to_zoned_datetime(clocktext::system_zone())
}

struct App {
    target_time: ZonedDateTime,
    command: Vec<String>,
    should_quit: bool,
}

impl App {
    fn new(target_time: ZonedDateTime, command: Vec<String>) -> App {
        App {
            target_time,
            command,
            should_quit: false,
        }
    }

    fn should_execute(&self) -> bool {
        now() >= self.target_time
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();

    if cli.command.is_empty() {
        eprintln!("Usage: runat <timestamp> <command> [args...]");
        eprintln!("Examples:");
        eprintln!("  runat 2024-01-01T12:00:00Z echo hello world    # UTC time");
        eprintln!("  runat 2024-01-01T12:00:00 echo hello world     # Local time");
        eprintln!("  runat \"2024-01-01 12:00\" echo hello world      # Local time");
        eprintln!(
            "  runat 12:00 echo hello world                   # Today/tomorrow at 12:00 local time"
        );
        exit(1);
    }

    let target_time = match parse_time_string(&cli.time, &now()) {
        Ok(time) => time,
        Err(e) => {
            eprintln!("Invalid timestamp format: {}", e);
            exit(1);
        }
    };

    if target_time <= now() {
        eprintln!("Target time must be in the future");
        exit(1);
    }

    // Setup terminal. The session restores it on every exit, a panic included.
    let mut session =
        altscreen::RatatuiSession::enter(altscreen::Options::default().mouse_capture(true))?;

    // Create app and run
    let app = App::new(target_time, cli.command);
    let command_to_run = run_app(session.terminal(), app)?;

    // Always restore terminal before doing anything else
    drop(session);

    // Now execute the command if we have one
    let command = command_to_run.as_deref().and_then(<[String]>::split_first);
    if let Some((program, args)) = command {
        let mut cmd = childenv::command(program);
        cmd.args(args);

        match cmd.status() {
            Ok(status) => {
                exit(status.code().unwrap_or(0));
            }
            Err(e) => {
                eprintln!("Failed to run command: {}", e);
                exit(1);
            }
        }
    }

    Ok(())
}

fn run_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    mut app: App,
) -> io::Result<Option<Vec<String>>> {
    let mut last_tick = Instant::now();
    let tick_rate = Duration::from_millis(1000);

    loop {
        terminal.draw(|f| ui(f, &app))?;

        let timeout = tick_rate
            .checked_sub(last_tick.elapsed())
            .unwrap_or_else(|| Duration::from_secs(0));

        if crossterm::event::poll(timeout)? {
            if let Event::Key(key) = event::read()? {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Char('c')
                        if key
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                    {
                        app.should_quit = true;
                    }
                    _ => {}
                }
            }
        }

        if last_tick.elapsed() >= tick_rate {
            last_tick = Instant::now();

            if app.should_execute() {
                // Exit TUI mode before running command
                break;
            }
        }

        if app.should_quit {
            return Ok(None);
        }
    }

    // Return the command to be executed
    Ok(Some(app.command))
}

fn ui(f: &mut Frame, app: &App) {
    let [now_area, target_area, remaining_area, command_area, help_area] = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(0),
        ])
        .areas(f.area());

    let now = now();
    let zone = now.time_zone();
    let remaining = app.target_time.duration_since(&now);

    let hours = remaining.as_hours();
    let minutes = remaining.as_mins() % 60;
    let seconds = remaining.as_secs() % 60;

    // Current time
    let current_time = Paragraph::new(format!(
        "Current time: {}",
        clocktext::date_clock_seconds(&now, zone)
    ))
    .block(Block::default().borders(Borders::NONE))
    .style(Style::default());
    f.render_widget(current_time, now_area);

    // Target time
    let target_time = Paragraph::new(format!(
        "Target time:  {}",
        clocktext::date_clock_seconds(&app.target_time, zone)
    ))
    .block(Block::default().borders(Borders::NONE))
    .style(Style::default());
    f.render_widget(target_time, target_area);

    // Time remaining
    let remaining_text = if remaining.as_secs() > 0 {
        format!("Time remaining: {:02}:{:02}:{:02}", hours, minutes, seconds)
    } else {
        "Time remaining: 00:00:00".to_string()
    };

    let time_remaining = Paragraph::new(remaining_text)
        .block(Block::default().borders(Borders::NONE))
        .style(Style::default().fg(Color::Red).add_modifier(Modifier::BOLD));
    f.render_widget(time_remaining, remaining_area);

    // Command
    let command_text = format!("Command: {}", app.command.join(" "));
    let command = Paragraph::new(command_text)
        .block(Block::default().borders(Borders::NONE))
        .style(Style::default().add_modifier(Modifier::BOLD));
    f.render_widget(command, command_area);

    // Instructions
    let instructions = Paragraph::new("Press CTRL-C to abort")
        .block(Block::default().borders(Borders::NONE))
        .style(Style::default())
        .alignment(Alignment::Center);
    f.render_widget(instructions, help_area);
}

/// The formats of a date and a clock time with no time zone.
const DATE_TIME_FORMATS: [&str; 3] = ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"];

/// The formats of a clock time with no date.
const TIME_FORMATS: [&str; 2] = ["%H:%M:%S", "%H:%M"];

/// The distance between a clock time and the same time in the opposite half of the day.
const HALF_DAY: SignedDuration = SignedDuration::from_hours(12);

/// Reads the time that a person wrote. `now` is the present time, in the time zone
/// of that person.
///
/// # Errors
///
/// Gives an error for text in no known format, and for a local time that a clock
/// change skips or repeats.
fn parse_time_string(time_str: &str, now: &ZonedDateTime) -> Result<ZonedDateTime, Box<dyn Error>> {
    let zone = now.time_zone();

    // Try parsing as RFC3339 (with timezone)
    if let Ok(instant) = time_str.parse::<Timestamp>() {
        return Ok(instant.to_zoned_datetime(zone.clone()));
    }

    // Try parsing common formats without timezone (assume local)
    for format in DATE_TIME_FORMATS {
        if let Ok(local) = civil::DateTime::strptime(format, time_str) {
            return local_time(local, zone);
        }
    }

    // For time-only formats, try parsing just the time
    for format in TIME_FORMATS {
        if let Ok(time) = civil::Time::strptime(format, time_str) {
            return next_at(time, now);
        }
    }

    Err(format!("Could not parse time: {}", time_str).into())
}

/// Gives the instant at which the clock of `zone` shows `local`.
///
/// # Errors
///
/// Gives an error for a local time that a clock change skips or repeats.
fn local_time(local: civil::DateTime, zone: &TimeZone) -> Result<ZonedDateTime, Box<dyn Error>> {
    zone.to_ambiguous_zoned_datetime(local)
        .unambiguous()
        .map_err(|_| "Invalid local time".into())
}

/// Gives the closest future time that a person can mean with the clock time `time`.
///
/// Each step goes from one clock time to a different one, and not over a number of
/// elapsed hours, because a day with a clock change does not have 24 hours. If the
/// clocks skip the time of a step, the result is the time after the change. If that
/// time occurs two times, the result is the first one.
///
/// # Errors
///
/// Gives an error when a clock change skips or repeats `time` today.
fn next_at(time: civil::Time, now: &ZonedDateTime) -> Result<ZonedDateTime, Box<dyn Error>> {
    let zone = now.time_zone();
    let mut local = now.date().to_datetime(time);
    let mut target = local_time(local, zone)?;

    if target <= *now {
        // Time has passed today, use tomorrow
        local = local.tomorrow()?;
        target = local.to_zoned_datetime(zone.clone())?;
    }

    // For 12-hour ambiguity: if the target is more than 12 hours away on the clock,
    // check if the opposite AM/PM would be closer and still in the future
    if local.duration_since(now.datetime()).as_hours() > HALF_DAY.as_hours() {
        let opposite = local.checked_sub(HALF_DAY)?;
        let alternative = opposite.to_zoned_datetime(zone.clone())?;
        if alternative > *now {
            // The alternative is in the future and closer, use it
            return Ok(alternative);
        }
    }

    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    /// Width of the test screen, wide enough for each line of the view.
    const SCREEN_WIDTH: u16 = 60;

    /// Height of the test screen, tall enough for each block of the view.
    const SCREEN_HEIGHT: u16 = 16;

    /// Draws the view of `app` and gives each row of the screen as text.
    fn screen_rows(app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(SCREEN_WIDTH, SCREEN_HEIGHT))
            .expect("a test terminal opens");
        terminal.draw(|f| ui(f, app)).expect("the view draws");
        let buffer = terminal.backend().buffer();
        (0..SCREEN_HEIGHT)
            .map(|y| {
                (0..SCREEN_WIDTH)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn the_target_time_shows_in_the_12_hour_format() {
        let target = civil::date(2026, 12, 3)
            .at(15, 45, 12, 0)
            .to_zoned_datetime(clocktext::system_zone())
            .expect("a local time that exists in each zone");
        let rows = screen_rows(&App::new(target, vec!["true".to_string()]));
        assert!(
            rows.iter()
                .any(|row| row.trim() == "Target time:  2026-12-03 3:45:12 PM"),
            "the view must show the target time, got:\n{}",
            rows.join("\n")
        );
    }

    /// The time zone of the tests of a clock change. In 2026, its clocks go forward
    /// on March 8, from 2:00 AM to 3:00 AM. They go back on November 1, from
    /// 2:00 AM to 1:00 AM.
    const NEW_YORK: &str = "America/New_York";

    /// The time that `runat` takes for `text`, or its error. The present time is
    /// `now`, in `zone`. The two times are RFC 3339 text.
    fn target_in(zone: &str, now: &str, text: &str) -> Result<String, String> {
        let now = now
            .parse::<Timestamp>()
            .expect("the present time is RFC 3339")
            .in_tz(zone)
            .expect("the time zone database of the system holds the zone: install tzdata");
        parse_time_string(text, &now)
            .map(|target| {
                target
                    .timestamp()
                    .display_with_offset(target.offset())
                    .to_string()
            })
            .map_err(|error| error.to_string())
    }

    /// Fails unless `runat` takes each time of `cases` in [`NEW_YORK`]. A case is the
    /// present time, the text of the person, and the time that `runat` takes.
    #[track_caller]
    fn assert_targets(cases: &[(&str, &str, &str)]) {
        for (now, text, expected) in cases {
            assert_eq!(
                target_in(NEW_YORK, now, text).as_deref(),
                Ok(*expected),
                "`runat {text}` at {now}"
            );
        }
    }

    /// Fails unless `runat` refuses each time of `cases` in [`NEW_YORK`] as a local
    /// time that is not valid. A case is the present time and the text of the person.
    #[track_caller]
    fn assert_no_local_time(cases: &[(&str, &str)]) {
        for (now, text) in cases {
            assert_eq!(
                target_in(NEW_YORK, now, text),
                Err("Invalid local time".to_string()),
                "`runat {text}` at {now}"
            );
        }
    }

    #[test]
    fn each_format_gives_its_time() {
        let now = "2026-06-15T08:00:00-04:00";
        assert_targets(&[
            (now, "2026-12-03T13:05:09Z", "2026-12-03T08:05:09-05:00"),
            (
                now,
                "2026-12-03T13:05:09+09:00",
                "2026-12-02T23:05:09-05:00",
            ),
            (now, "2026-12-03T13:05:09", "2026-12-03T13:05:09-05:00"),
            (now, "2026-12-03 13:05:09", "2026-12-03T13:05:09-05:00"),
            (now, "2026-12-03 13:05", "2026-12-03T13:05:00-05:00"),
            (now, "13:05:09", "2026-06-15T13:05:09-04:00"),
            (now, "13:05", "2026-06-15T13:05:00-04:00"),
            (now, "9:05", "2026-06-15T09:05:00-04:00"),
        ]);
    }

    #[test]
    fn text_in_no_known_format_gives_an_error() {
        for text in ["", "noon", "25:00", "9", "2026-12-03", "2026-02-29 12:00"] {
            assert_eq!(
                target_in(NEW_YORK, "2026-06-15T08:00:00-04:00", text),
                Err(format!("Could not parse time: {text}"))
            );
        }
    }

    #[test]
    fn a_clock_time_that_is_past_is_on_the_next_day() {
        assert_targets(&[
            (
                "2026-06-15T22:00:00-04:00",
                "9:00",
                "2026-06-16T09:00:00-04:00",
            ),
            // The present time is past too.
            (
                "2026-06-15T22:00:00-04:00",
                "22:00",
                "2026-06-16T10:00:00-04:00",
            ),
            (
                "2026-06-30T23:30:00-04:00",
                "0:15",
                "2026-07-01T00:15:00-04:00",
            ),
        ]);
    }

    /// A person can write `9:00` for 9:00 PM. Thus a clock time that is 13 hours away
    /// or more gives the time 12 hours before it.
    #[test]
    fn a_clock_time_that_is_far_away_gives_the_opposite_half_of_the_day() {
        assert_targets(&[
            (
                "2026-06-15T14:00:00-04:00",
                "9:00",
                "2026-06-15T21:00:00-04:00",
            ),
            (
                "2026-06-15T20:00:00-04:00",
                "9:00",
                "2026-06-15T21:00:00-04:00",
            ),
            (
                "2026-06-15T20:00:01-04:00",
                "9:00",
                "2026-06-16T09:00:00-04:00",
            ),
            (
                "2026-06-15T01:00:00-04:00",
                "15:00",
                "2026-06-15T03:00:00-04:00",
            ),
        ]);
    }

    #[test]
    fn a_local_time_that_the_clocks_skip_is_an_error() {
        assert_no_local_time(&[
            ("2026-03-01T12:00:00-05:00", "2026-03-08T02:30:00"),
            ("2026-03-01T12:00:00-05:00", "2026-03-08 02:30:00"),
            ("2026-03-01T12:00:00-05:00", "2026-03-08 2:30"),
            // A clock time of today, before and after the clock change.
            ("2026-03-08T00:30:00-05:00", "2:30"),
            ("2026-03-08T10:00:00-04:00", "2:30:00"),
        ]);
    }

    #[test]
    fn a_local_time_that_occurs_two_times_is_an_error() {
        assert_no_local_time(&[
            ("2026-10-25T12:00:00-04:00", "2026-11-01T01:30:00"),
            ("2026-10-25T12:00:00-04:00", "2026-11-01 01:30:00"),
            ("2026-10-25T12:00:00-04:00", "2026-11-01 1:30"),
            // A clock time of today, before and after the clock change.
            ("2026-11-01T00:30:00-04:00", "1:30"),
            ("2026-11-01T10:00:00-05:00", "1:30:00"),
        ]);
    }

    /// In Havana, the clocks go forward at midnight, from 12:00 AM to 1:00 AM.
    #[test]
    fn a_day_with_no_midnight_has_its_clock_times() {
        assert_eq!(
            target_in("America/Havana", "2026-03-08T01:30:00-04:00", "9:00").as_deref(),
            Ok("2026-03-08T09:00:00-04:00")
        );
    }

    /// On the day before a clock change, a clock time of the next day always has a
    /// result. For a time that the clocks skip, it is the time after the change. For
    /// a time that occurs two times, it is the first one.
    #[test]
    fn a_clock_time_of_the_next_day_that_the_clocks_skip_or_repeat_has_a_result() {
        assert_targets(&[
            (
                "2026-03-07T20:00:00-05:00",
                "2:30",
                "2026-03-08T03:30:00-04:00",
            ),
            (
                "2026-10-31T20:00:00-04:00",
                "1:30",
                "2026-11-01T01:30:00-04:00",
            ),
        ]);
    }

    /// The opposite half of the day comes from the clock time that the person wrote,
    /// also when the clocks change between the two.
    #[test]
    fn the_opposite_half_of_the_day_is_on_the_evening_before_a_clock_change() {
        assert_targets(&[
            (
                "2026-03-07T13:00:00-05:00",
                "2:30",
                "2026-03-07T14:30:00-05:00",
            ),
            (
                "2026-03-07T19:30:00-05:00",
                "9:00",
                "2026-03-07T21:00:00-05:00",
            ),
            (
                "2026-10-31T19:30:00-04:00",
                "9:00",
                "2026-10-31T21:00:00-04:00",
            ),
        ]);
    }

    /// The next day has 23 or 25 hours, thus 24 hours later is a different clock time.
    #[test]
    fn a_past_clock_time_keeps_its_hour_on_the_evening_before_a_clock_change() {
        assert_targets(&[
            (
                "2026-03-07T20:30:00-05:00",
                "9:00",
                "2026-03-08T09:00:00-04:00",
            ),
            (
                "2026-03-07T22:00:00-05:00",
                "9:00",
                "2026-03-08T09:00:00-04:00",
            ),
            (
                "2026-10-31T20:30:00-04:00",
                "9:00",
                "2026-11-01T09:00:00-05:00",
            ),
            (
                "2026-10-31T22:00:00-04:00",
                "9:00",
                "2026-11-01T09:00:00-05:00",
            ),
        ]);
    }

    /// The step to the opposite half of the day is 12 hours of the clock, and so is
    /// the distance that permits it.
    #[test]
    fn the_opposite_half_of_the_day_keeps_its_hour_across_a_clock_change() {
        assert_targets(&[
            (
                "2026-03-08T00:10:00-05:00",
                "13:30",
                "2026-03-08T01:30:00-05:00",
            ),
            (
                "2026-10-31T23:30:00-04:00",
                "12:45",
                "2026-11-01T00:45:00-04:00",
            ),
            (
                "2026-11-01T00:10:00-04:00",
                "12:45",
                "2026-11-01T12:45:00-05:00",
            ),
            // 1:30 AM occurs two times, and the first one is the closest.
            (
                "2026-11-01T00:10:00-04:00",
                "13:30",
                "2026-11-01T01:30:00-04:00",
            ),
        ]);
    }

    /// The clocks skip 2:30 AM. Thus the target is the time after the change, as it is
    /// for a person who writes `2:30`.
    #[test]
    fn an_opposite_half_of_the_day_that_the_clocks_skip_is_after_the_change() {
        assert_targets(&[
            (
                "2026-03-07T15:10:00-05:00",
                "14:30",
                "2026-03-08T03:30:00-04:00",
            ),
            (
                "2026-03-08T00:30:00-05:00",
                "14:30",
                "2026-03-08T03:30:00-04:00",
            ),
        ]);
    }

    /// At Troll station, the clocks go back two hours, from 3:00 AM to 1:00 AM. At the
    /// second 1:10 AM, the first 2:30 AM is past.
    #[test]
    fn an_opposite_half_of_the_day_that_is_past_is_no_target() {
        assert_eq!(
            target_in("Antarctica/Troll", "2026-10-25T01:10:00+00:00", "14:30").as_deref(),
            Ok("2026-10-25T14:30:00+00:00")
        );
    }

    /// The clock time from the present time to the target, for a present time of
    /// `hour`:10 on `date` in [`NEW_YORK`].
    fn clock_distance(date: civil::Date, hour: i8, text: &str) -> SignedDuration {
        let now = date
            .at(hour, 10, 0, 0)
            .in_tz(NEW_YORK)
            .expect("the time zone database of the system holds the zone: install tzdata");
        parse_time_string(text, &now)
            .expect("the clock time has a target")
            .datetime()
            .duration_since(now.datetime())
    }

    #[test]
    fn the_day_before_a_clock_change_gives_the_clock_times_of_each_other_day() {
        let ordinary = civil::date(2026, 6, 15);
        // The clocks skip this time, and the target is one hour later.
        let skipped = civil::date(2026, 3, 8).at(2, 30, 0, 0);
        for before in [civil::date(2026, 3, 7), civil::date(2026, 10, 31)] {
            for hour in 0..24 {
                for text in (0..24).map(|typed| format!("{typed}:30")) {
                    let mut expected = clock_distance(ordinary, hour, &text);
                    if before.at(hour, 10, 0, 0) + expected == skipped {
                        expected += SignedDuration::from_hours(1);
                    }
                    assert_eq!(
                        clock_distance(before, hour, &text),
                        expected,
                        "`runat {text}` at {hour}:10 on {before}"
                    );
                }
            }
        }
    }
}
