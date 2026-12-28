//! Black-box tests of the bytes that `ic` writes for the frames of a video.
//!
//! A fake `ffprobe` states the size, the rate and the duration of the video, and
//! a fake `ffmpeg` prints a known number of raw frames. The tests thus need no
//! installed tool, and the machine cannot change the number of the frames.
//!
//! `ic` has no terminal in these tests, so it takes the fallback of 80 columns
//! by 24 rows. Standard output is a pipe that holds each byte of the run.

use std::process::Command;

use crate::common::emit::{run, Scratch};
use crate::common::TERM_XTERM_256COLOR;

/// The name that this module puts in its scratch directories.
const TARGET_NAME: &str = "video-frames";

/// The number of frames that the fake `ffmpeg` prints.
const FRAME_COUNT: usize = 3;

/// The raw pixels of one frame: 2 pixels by 2, and 3 bytes for each pixel.
///
/// Each byte is a letter, so the shell script can print a frame as text.
const FRAME_PIXELS: &str = "AZazAZazAZaz";

/// The answers of `ffprobe`. The video says that it takes one second, so the
/// end of the frames ends the run, and not the clock of the video.
const FAKE_FFPROBE: &str = "#!/bin/sh\n\
     case \"$*\" in\n\
     *width,height*) printf '2\\n2\\n' ;;\n\
     *frame_rate*) printf 'avg_frame_rate=100/1\\nr_frame_rate=100/1\\n' ;;\n\
     *duration*) printf '1.0\\n' ;;\n\
     esac\n";

/// The code that hides the cursor. `ic` sends it at the end of its entry into
/// the alternate screen, so the first frame starts directly after it.
const HIDE_CURSOR: &str = "\x1b[?25l";

/// The code that shows the cursor again. `ic` sends it after the last frame.
const SHOW_CURSOR: &str = "\x1b[?25h";

/// The start and the end of a Sixel picture.
const SIXEL: (&str, &str) = ("\x1bP", "\x1b\\");

/// The start and the end of the progress bar, on the last row of the fallback
/// terminal.
const PROGRESS_BAR: (&str, &str) = ("\x1b[24;1H\x1b[2K", "]");

/// One part of the output of a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The mark that starts a synchronized update.
    UpdateStart,
    /// The mark that ends a synchronized update.
    UpdateEnd,
    /// The iTerm2 code that clears the scrollback.
    ClearScrollback,
    /// The erase of the whole screen, which also moves the cursor home.
    ClearScreen,
    /// The move of the cursor to the first cell, with no erase.
    Home,
    /// One Sixel picture.
    Picture,
    /// The row of the time and the progress bar.
    ProgressBar,
}

/// The parts that are one fixed sequence.
const FIXED_PARTS: [(&str, Part); 5] = [
    ("\x1b[?2026h", Part::UpdateStart),
    ("\x1b[?2026l", Part::UpdateEnd),
    ("\x1b]1337;ClearScrollback\x07", Part::ClearScrollback),
    ("\x1b[2J\x1b[H", Part::ClearScreen),
    ("\x1b[1;1H", Part::Home),
];

/// Split the output of the frames into its parts.
///
/// # Panics
/// Panics at the first byte that starts no known part, so no byte of the output
/// stays out of the comparison.
fn parts_of(frames: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut rest = frames;
    while !rest.is_empty() {
        let fixed = FIXED_PARTS
            .iter()
            .find_map(|(bytes, part)| Some((rest.strip_prefix(bytes)?, *part)));
        let (after, part) = fixed
            .or_else(|| Some((after_block(rest, SIXEL)?, Part::Picture)))
            .or_else(|| Some((after_block(rest, PROGRESS_BAR)?, Part::ProgressBar)))
            .unwrap_or_else(|| {
                let start: String = rest.chars().take(40).collect();
                panic!("no part of a frame starts with {start:?}, after {parts:?}")
            });
        parts.push(part);
        rest = after;
    }
    parts
}

/// The text after the block that `rest` starts with, or [`None`] when `rest`
/// does not start with a whole block.
fn after_block<'a>(rest: &'a str, (start, end): (&str, &str)) -> Option<&'a str> {
    let (_, after) = rest.strip_prefix(start)?.split_once(end)?;
    Some(after)
}

/// Play the fake video, and give the output between the entry into the alternate
/// screen and the exit from it.
///
/// The `PATH` holds only the two fake tools, so `ic` finds no `ps` and reads no
/// process tree of the test runner. `MUXIAVELLI` selects Sixel. The run keeps
/// each frame, so a loaded machine cannot drop one.
///
/// # Panics
/// Panics when the run fails, or when its output holds no alternate screen.
fn play(test: &str) -> String {
    let scratch = Scratch::new(TARGET_NAME, test);
    let fake_ffmpeg = format!(
        "#!/bin/sh\n[ \"$1\" = -version ] || printf %s {}\n",
        FRAME_PIXELS.repeat(FRAME_COUNT)
    );
    for (name, script) in [("ffmpeg", fake_ffmpeg.as_str()), ("ffprobe", FAKE_FFPROBE)] {
        gitscratch::testing::executable::write_executable(scratch.path(name), script)
            .expect("the fake tool must be written");
    }

    let mut command: Command = childenv::fixture_command(env!("CARGO_BIN_EXE_ic"));
    command
        .arg(scratch.file("clip.mp4", b"the fake tools do not read this file"))
        // Each frame clears the scrollback, so each frame holds each part.
        .args(["--do-not-drop-frames", "--memory-cleanup-frequency", "1"])
        .env_clear()
        .env("PATH", &scratch.dir)
        .env("TERM", TERM_XTERM_256COLOR)
        .env("MUXIAVELLI", "1")
        .env("MUXIAVELLI_IMAGE_PROTOCOLS", "sixel");
    let done = run(&mut command);
    assert_eq!(done.code, Some(0), "the video must play: {}", done.stderr);

    let (_, entered) = done
        .stdout
        .split_once(HIDE_CURSOR)
        .expect("the video must enter the alternate screen");
    let (frames, _) = entered
        .split_once(SHOW_CURSOR)
        .expect("the video must leave the alternate screen");
    frames.to_owned()
}

/// Each frame clears its place, draws its picture, and draws the progress bar
/// inside one synchronized update. No byte of a frame is outside the two marks,
/// thus a terminal or a multiplexer never shows a part of a frame.
///
/// Only the first frame erases the whole screen.
#[test]
fn each_frame_of_a_video_is_one_synchronized_update() {
    let frame = |place: Part| {
        [
            Part::UpdateStart,
            Part::ClearScrollback,
            place,
            Part::Picture,
            Part::ProgressBar,
            Part::UpdateEnd,
        ]
    };
    let expected = [
        frame(Part::ClearScreen),
        frame(Part::Home),
        frame(Part::Home),
    ]
    .concat();

    assert_eq!(parts_of(&play("each-frame")), expected);
}
