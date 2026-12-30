//! Tests of the cursor that the player shows.

use termstate::cursor_settings::CursorSettings;
use termstate::{TerminalState, TerminalTheme};
use termvideo::{Event, EventType};

use super::{css_rule, page, recording, run_node};
use crate::Recording;

/// A recording of 80 by 24 with one output event for each of `outputs`: the
/// first at 0 s, and each next one a second later.
fn recording_with_outputs(outputs: &[&str]) -> Recording {
    let mut recording = recording(Vec::new());
    recording.events = outputs
        .iter()
        .zip(0_u32..)
        .map(|(data, second)| Event {
            time: f64::from(second),
            event_type: EventType::Output,
            data: (*data).to_string(),
        })
        .collect();
    recording.duration = outputs.len() as f64;
    recording
}

/// The private sequence that sets a blink rate of 4.
const BLINK_FAST: &str = "\x1b]7990;blink-rate=4\x07";

/// Parses each write that waits in the terminal of the player, and then
/// reads the time of one blink.
const BLINK_PERIOD: &str = "const period = () => {
    player.terminal.parseQueue();
    return document.getElementById('terminal').style['--cursor-blink-period'];
};";

#[test]
fn the_player_blinks_at_the_rate_that_the_emulator_reads_under_node() {
    let private = |fields: &str| format!("\x1b]7990;{fields}\x07");
    // The first six values are rates. Each other one is no rate.
    let mut changes: Vec<String> = [
        "4",
        "0.1",
        "0.3",
        "2.50",
        "10",
        "04",
        "",
        "0",
        "0.09",
        "10.1",
        "-1",
        "+2",
        "1e0",
        "2.",
        ".5",
        "2.5.1",
        " 2",
        "2 ",
        "0x2",
        "inf",
        "Infinity",
        "NaN",
        "fast",
        "2=4",
        "日本語",
        "２",
    ]
    .iter()
    .map(|value| private(&format!("blink-rate={value}")))
    .collect();
    changes.extend(
        [
            "",
            ";",
            "blink-rate",
            "blink-rate2",
            "blink-rates=4",
            "BLINK-RATE=4",
            "opacity=0.5",
            "opacity=0.5;blink-rate=4;shape=circle",
            "blink-rate=5;blink-rate=4",
            "blink-rate=4;blink-rate=fast",
        ]
        .map(private),
    );
    changes.extend(
        [
            "\x1b]7990\x07",
            "\x1b]7990\x1b\\",
            "\x1b]7990;blink-rate=4\x1b\\",
            "\x1b]12;#ff0000\x07",
            "\x1bc",
            "\x1b[!p",
            "\x1b[61\"p",
            "\x1b[64;1\"p",
            "\x1b[60\"p",
            "\x1b[65\"p",
            "\x1b[\"p",
        ]
        .map(String::from),
    );
    // Each event first sets a rate of 3, thus its result does not depend on
    // the events before it.
    let outputs: Vec<String> = changes
        .iter()
        .map(|change| format!("{}{change}", private("blink-rate=3")))
        .collect();
    let outputs: Vec<&str> = outputs.iter().map(String::as_str).collect();
    let mut terminal = TerminalState::new(80, 24, TerminalTheme::auto());
    let expected: Vec<String> = outputs
        .iter()
        .map(|output| {
            terminal.process_output(output).expect("a feed");
            let rate = terminal.cursor_look().settings.blink_rate;
            format!("{}s", 1.0 / rate.get())
        })
        .collect();

    let periods = run_node(
        &recording_with_outputs(&outputs),
        &format!(
            "{BLINK_PERIOD}
            for (let time = 0; time < {}; time++) {{
                player.seekTo(time);
                console.log(period());
            }}",
            outputs.len()
        ),
    );

    let rows = |periods: &[String]| -> Vec<String> {
        outputs
            .iter()
            .zip(periods)
            .map(|(output, period)| format!("{output:?} gives {period}"))
            .collect()
    };
    assert_eq!(rows(&periods), rows(&expected));
    assert_eq!(periods.len(), outputs.len());
}

#[test]
fn a_seek_and_a_restart_start_with_the_default_blink_rate_under_node() {
    let lines = run_node(
        &recording_with_outputs(&["a", BLINK_FAST, "b"]),
        &format!(
            "{BLINK_PERIOD}
            console.log(period());
            player.seekTo(2);
            console.log(period());
            player.seekTo(0);
            console.log(period());
            player.seekTo(1);
            console.log(period());
            player.restart();
            console.log(period());"
        ),
    );
    assert_eq!(lines, ["1s", "0.25s", "1s", "0.25s", "1s"]);
}

#[test]
fn a_seek_back_and_a_restart_drop_the_output_that_the_terminal_did_not_parse_yet_under_node() {
    // No `period()` is between the two steps, thus the old output still waits.
    let lines = run_node(
        &recording_with_outputs(&["a", BLINK_FAST, "b"]),
        &format!(
            "{BLINK_PERIOD}
            player.seekTo(2);
            player.seekTo(0);
            console.log(period());
            player.seekTo(2);
            player.restart();
            console.log(period());"
        ),
    );
    assert_eq!(lines, ["1s", "1s"]);
}

#[test]
fn a_seek_back_and_a_restart_write_a_reset_after_the_old_output_under_node() {
    // The terminal shows only the output after the last RIS.
    let lines = run_node(
        &recording_with_outputs(&["a", "b"]),
        r"const shown = () => JSON.stringify(player.terminal.queue.join('').split('\x1bc').pop());
        player.seekTo(1);
        player.seekTo(0);
        console.log(shown());
        player.seekTo(1);
        player.restart();
        console.log(shown());",
    );
    assert_eq!(lines, [r#""a""#, r#""""#]);
}

#[test]
fn the_player_finds_a_blink_rate_that_two_events_split_under_node() {
    let mut recording = recording_with_outputs(&["\x1b]79", "90;blink-rate=4\x07"]);
    // An input event between the two is not a part of the output.
    recording.events.insert(
        1,
        Event {
            time: 0.5,
            event_type: EventType::Input,
            data: String::from("q"),
        },
    );
    let lines = run_node(
        &recording,
        &format!("{BLINK_PERIOD} player.seekTo(1); console.log(period());"),
    );
    assert_eq!(lines, ["0.25s"]);
}

#[test]
fn a_page_with_a_blink_rate_sets_the_time_of_the_blink_of_xterm() {
    let html = page(&recording_with_outputs(&[BLINK_FAST]), false);
    let cursor = css_rule(&html, "#terminal .xterm-cursor.xterm-cursor-blink");
    assert!(
        cursor.contains("animation-duration: var(--cursor-blink-period);"),
        "{cursor}"
    );
}

#[test]
fn a_page_of_a_recording_with_no_cursor_setting_holds_no_code_for_one() {
    for output in [
        "a",
        "\x1b[5 q",
        // A hard cut of nle writes the reset, which sets nothing.
        "\x1b]7990\x1b\\",
        "7990;blink-rate=4",
        // The emulator of the video does not know the 8-bit introducer.
        "\u{9d}7990;blink-rate=4\u{9c}",
    ] {
        let mut terminal = TerminalState::new(80, 24, TerminalTheme::auto());
        terminal.process_output(output).expect("a feed");
        let settings = terminal.cursor_look().settings;
        assert_eq!(settings, CursorSettings::default(), "{output:?}");

        let mut recording = recording_with_outputs(&[output]);
        recording.events.push(Event {
            time: 0.5,
            event_type: EventType::Input,
            data: String::from(BLINK_FAST),
        });
        let html = page(&recording, false);
        for code in ["CursorSettings", "cursorSettings", "--cursor-blink-period"] {
            assert!(!html.contains(code), "{output:?}: {code}");
        }
    }
}
