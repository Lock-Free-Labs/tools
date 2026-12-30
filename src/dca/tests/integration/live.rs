//! `dca` on a pseudo-terminal, with the real files of a Linux host.

use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, ExitStatus, MasterPty, PtySize};

use crate::linux::one_device;

/// An interval that does not end in a test, thus only a key or a new size of the
/// terminal gives a second frame.
const NO_SECOND_READING: [&str; 4] = ["--interval", "1h", "--window", WINDOW];

/// The window of [`NO_SECOND_READING`], which is the end of each frame.
const WINDOW: &str = "11d";

/// The code that leaves the alternate screen.
const LEAVE: &str = "\x1b[?1049l";

/// The code that clears the screen before each frame.
const CLEAR: &str = "\x1b[2J";

/// The longest time from the start of `dca` to its end. A live view writes without end,
/// thus a limit for each part of its output does not stop a test that hangs.
const RUN_LIMIT: Duration = testwait::EVENT_BOUND;

/// The size of a terminal.
fn size(columns: u16) -> PtySize {
    PtySize {
        rows: 24,
        cols: columns,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// A run of `dca` on a terminal.
struct Run {
    child: Box<dyn Child + Send + Sync>,
    terminal: Box<dyn MasterPty + Send>,
    keys: Box<dyn Write + Send>,
    chunks: Receiver<Vec<u8>>,
    /// The instant at which a run that did not end fails its test.
    deadline: Instant,
    /// The output that [`Run::wait_for`] did not take.
    shown: Vec<u8>,
}

impl Run {
    /// Starts `dca` with `arguments` and one device, on a terminal of 24 rows and
    /// 100 columns.
    ///
    /// `COLUMNS` holds a different width, as in a shell that gives its old width to
    /// its children. The width of the terminal must win.
    fn start(arguments: &[&str]) -> Self {
        let pair = native_pty_system()
            .openpty(size(100))
            .expect("the pseudo-terminal opens");
        #[expect(
            clippy::disallowed_methods,
            reason = "portable-pty has no entrance in childenv, so the loop below applies its rule by name"
        )]
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_dca"));
        for name in
            childenv::inherited_git_variables(childenv::InheritedGitEnvironment::ShedEverything)
        {
            command.env_remove(name);
        }
        command.args(["--device", &one_device()]);
        command.args(arguments);
        command.env("TERM", "xterm-256color");
        command.env("COLUMNS", "40");
        let child = pair.slave.spawn_command(command).expect("dca starts");
        drop(pair.slave);
        let keys = pair.master.take_writer().expect("a writer");
        let mut reader = pair.master.try_clone_reader().expect("a reader");
        let (sender, chunks) = channel();
        std::thread::spawn(move || {
            let mut chunk = [0_u8; 4096];
            while let Ok(read @ 1..) = reader.read(&mut chunk) {
                let bytes = chunk.iter().take(read).copied().collect();
                if sender.send(bytes).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            terminal: pair.master,
            keys,
            chunks,
            deadline: Instant::now() + RUN_LIMIT,
            shown: Vec::new(),
        }
    }

    /// Waits for more output, until the deadline of the run.
    fn read_chunk(&mut self) -> Result<(), RecvTimeoutError> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        // `recv_timeout` gives a chunk that is there already, also with no time left.
        if left.is_zero() {
            return Err(RecvTimeoutError::Timeout);
        }
        self.shown.extend(self.chunks.recv_timeout(left)?);
        Ok(())
    }

    /// Reads the output up to and with `text`, and gives it.
    fn wait_for(&mut self, text: &str) -> String {
        loop {
            let place = self
                .shown
                .windows(text.len())
                .position(|part| part == text.as_bytes());
            if let Some(place) = place {
                let taken: Vec<u8> = self.shown.drain(..place + text.len()).collect();
                return String::from_utf8_lossy(&taken).into_owned();
            }
            if self.read_chunk().is_err() {
                self.fail(&format!("no {text:?}"));
            }
        }
    }

    /// Fails the test with `problem` and the output.
    fn fail(&self, problem: &str) -> ! {
        panic!("{problem} in {:?}", String::from_utf8_lossy(&self.shown));
    }

    /// Reads one complete frame, and gives its text without the colors.
    fn frame(&mut self) -> String {
        self.wait_for(CLEAR);
        testcolor::strip_ansi(&self.wait_for(WINDOW))
    }

    /// Types `keys`.
    fn press(&mut self, keys: &str) {
        self.keys
            .write_all(keys.as_bytes())
            .and_then(|()| self.keys.flush())
            .expect("the terminal takes the keys");
    }

    /// Reads the output to its end, and gives it with the exit status.
    fn finish(mut self) -> (String, ExitStatus) {
        loop {
            match self.read_chunk() {
                Ok(()) => {}
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => self.fail("no end of the output"),
            }
        }
        let status = self.child.wait().expect("the status of dca");
        (String::from_utf8_lossy(&self.shown).into_owned(), status)
    }
}

/// A test can panic at each place, and `dca` does not end by itself.
impl Drop for Run {
    fn drop(&mut self) {
        // After the end of the child, its process ID can be that of a different process.
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The columns of the widest line of `frame`.
fn widest(frame: &str) -> usize {
    frame
        .lines()
        .map(|line| line.trim_end_matches('\r').chars().count())
        .max()
        .unwrap_or_default()
}

#[test]
fn a_terminal_gives_the_live_view_until_a_quit_key() {
    for key in ["q", "\x1b", "\x03"] {
        let mut run = Run::start(&NO_SECOND_READING);
        let frame = run.frame();
        run.press(key);
        run.wait_for(LEAVE);
        let (rest, status) = run.finish();
        assert!(status.success(), "{key:?}: {status:?} {rest:?}");

        assert!(frame.starts_with("dca · "), "{frame}");
        let device = one_device();
        for label in [
            " Dirty ",
            " Writeback ",
            " Time to drain ",
            &format!(" {device} reads "),
            &format!(" {device} writes "),
        ] {
            let row = frame.lines().find(|line| line.starts_with(label));
            let row = row.unwrap_or_else(|| panic!("no row{label}in {frame}"));
            // One reading is in the history, and it is at the right edge.
            let has_glyph = row
                .chars()
                .any(|glyph| sparkline::GLYPHS.contains(&glyph) || glyph == '╳');
            assert!(has_glyph, "no reading in {row:?}");
        }
        // The footer has one line only in a terminal of 100 columns.
        let footer = frame.lines().last().unwrap_or_default();
        assert!(footer.starts_with(" write "), "{frame}");
        assert!(widest(&frame) <= 99, "{frame}");
    }
}

#[test]
fn each_interval_takes_a_reading() {
    let mut run = Run::start(&["--interval", "250ms", "--window", WINDOW]);
    let clock = |frame: &str| {
        let header = frame.lines().next().unwrap_or_default().trim_end();
        header.rsplit("  ").next().unwrap_or_default().to_owned()
    };
    let first = clock(&run.frame());
    assert!(
        first.ends_with(" AM") || first.ends_with(" PM"),
        "{first:?} is not a local time"
    );
    // The clock changes only with a new frame, and only an interval gives one.
    while clock(&run.frame()) == first {}
    run.press("q");
    let (_, status) = run.finish();
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_new_size_of_the_terminal_draws_the_frame_again() {
    let mut run = Run::start(&NO_SECOND_READING);
    assert!(widest(&run.frame()) > 59);
    run.terminal
        .resize(size(60))
        .expect("the terminal takes its new size");
    let frame = run.frame();
    run.press("q");
    let (_, status) = run.finish();
    assert!(status.success(), "{status:?}");
    assert_eq!(
        widest(&frame),
        59,
        "the clock is at the right edge: {frame}"
    );
}

#[test]
fn one_shot_and_json_give_the_report_on_a_terminal() {
    let report = |arguments: &[&str]| {
        let (text, status) = Run::start(&[&["--interval", "250ms"], arguments].concat()).finish();
        assert!(status.success(), "{status:?}: {text}");
        assert!(!text.contains(LEAVE), "{arguments:?}: {text:?}");
        text
    };
    let text = report(&["--one-shot"]);
    assert!(text.starts_with("State "), "{text}");
    let text = report(&["--format", "json"]);
    let json: serde_json::Value = serde_json::from_str(&text).expect("one JSON object");
    assert!(json["state"].is_string(), "{json}");
}
