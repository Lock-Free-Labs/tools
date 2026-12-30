//! `dca` on a pseudo-terminal, with the real files of a Linux host.

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, SendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, ExitStatus, MasterPty, PtySize};
use rustix::fs::{Mode, OFlags};
use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};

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

/// The pause between two looks for the end of `dca`.
const END_POLL: Duration = Duration::from_millis(20);

/// A child that ends with its test.
struct Child(std::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The size of a terminal.
fn size(columns: u16) -> PtySize {
    PtySize {
        rows: 24,
        cols: columns,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// The shell that starts `dca` with an ignored `SIGHUP`. `portable-pty` gives each
/// stop signal its default action. An ignored signal stays ignored after `exec`.
const SHELL: &str = "/bin/sh";

/// The script that starts `dca` as `nohup` does.
const IGNORE_HANGUP: &str = "trap '' HUP; exec \"$0\" \"$@\"";

/// The program under test.
const DCA: &str = env!("CARGO_BIN_EXE_dca");

/// A run of `dca` on a terminal.
struct Run {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    /// `None` after [`Run::close_terminal`].
    terminal: Option<Box<dyn MasterPty + Send>>,
    /// `None` before the first [`Run::press`]. The drop of this writer types a
    /// newline and an end of file.
    keys: Option<Box<dyn Write + Send>>,
    /// `None` after [`Run::close_terminal`].
    chunks: Option<Receiver<Vec<u8>>>,
    /// The thread that reads the terminal. `None` after [`Run::close_terminal`].
    reader: Option<JoinHandle<()>>,
    /// Closed at the end of that thread.
    reader_end: Receiver<()>,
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
        Self::start_program(&[DCA], arguments)
    }

    /// Does the same as [`Run::start`], but `dca` starts with an ignored `SIGHUP`.
    fn start_with_ignored_hangup(arguments: &[&str]) -> Self {
        Self::start_program(&[SHELL, "-c", IGNORE_HANGUP, DCA], arguments)
    }

    /// Starts the command `program`, which ends in `dca`, for [`Run::start`].
    fn start_program(program: &[&str], arguments: &[&str]) -> Self {
        let (first, rest) = program.split_first().expect("a program");
        let pair = native_pty_system()
            .openpty(size(100))
            .expect("the pseudo-terminal opens");
        #[expect(
            clippy::disallowed_methods,
            reason = "portable-pty has no entrance in childenv, so the loop below applies its rule by name"
        )]
        let mut command = CommandBuilder::new(first);
        for name in
            childenv::inherited_git_variables(childenv::InheritedGitEnvironment::ShedEverything)
        {
            command.env_remove(name);
        }
        command.args(rest);
        command.args(["--device", &one_device()]);
        command.args(arguments);
        command.env("TERM", "xterm-256color");
        command.env("COLUMNS", "40");
        let child = pair.slave.spawn_command(command).expect("dca starts");
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().expect("a reader");
        let (sender, chunks) = channel();
        let (at_end, reader_end) = channel::<()>();
        // After the drop of the receiver, the thread reads to the end of one more
        // frame, and then it ends.
        let reader = std::thread::spawn(move || {
            let _dropped_at_the_end = at_end;
            let mut chunk = [0_u8; 4096];
            let mut last_frame = Vec::new();
            while let Ok(read @ 1..) = reader.read(&mut chunk) {
                let bytes = chunk.iter().take(read).copied().collect();
                if let Err(SendError(bytes)) = sender.send(bytes) {
                    last_frame.extend(bytes);
                    if String::from_utf8_lossy(&last_frame).contains(WINDOW) {
                        break;
                    }
                }
            }
        });
        Self {
            child,
            terminal: Some(pair.master),
            keys: None,
            chunks: Some(chunks),
            reader: Some(reader),
            reader_end,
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
        let chunks = self.chunks.as_ref().expect("the terminal is open");
        self.shown.extend(chunks.recv_timeout(left)?);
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
        let terminal = self.terminal.as_ref().expect("the terminal is open");
        let writer = self
            .keys
            .get_or_insert_with(|| terminal.take_writer().expect("a writer"));
        writer
            .write_all(keys.as_bytes())
            .and_then(|()| writer.flush())
            .expect("the terminal takes the keys");
    }

    /// Gives the terminal a new size.
    fn resize(&self, columns: u16) {
        self.terminal
            .as_ref()
            .expect("the terminal is open")
            .resize(size(columns))
            .expect("the terminal takes its new size");
    }

    /// Closes the terminal, and gives the exit status of `dca`. Call it only after
    /// a complete frame, and before each [`Run::press`].
    fn close_terminal(mut self) -> ExitStatus {
        // The thread holds a copy of the terminal, thus it must end first. The new
        // size gives it one more frame.
        drop(self.chunks.take());
        self.resize(60);
        let left = self.deadline.saturating_duration_since(Instant::now());
        if let Err(RecvTimeoutError::Timeout) = self.reader_end.recv_timeout(left) {
            self.fail("no frame after the last resize");
        }
        let reader = self.reader.take().expect("the terminal is open");
        reader.join().expect("the thread that reads the terminal");
        drop(self.terminal.take());
        loop {
            if let Some(status) = self.child.try_wait().expect("the status of dca") {
                return status;
            }
            if Instant::now() >= self.deadline {
                self.fail("dca did not end");
            }
            std::thread::sleep(END_POLL);
        }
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
    run.resize(60);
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

/// A parent can set `SIGHUP` to ignore, as `nohup` does. No signal then tells
/// `dca` that its terminal closed, and no interval ends in this test.
#[test]
fn a_closed_terminal_ends_the_view_when_the_hangup_is_ignored() {
    let mut run = Run::start_with_ignored_hangup(&NO_SECOND_READING);
    run.frame();
    let status = run.close_terminal();
    assert_eq!(status.exit_code(), 0, "{status:?}");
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

/// The two ends of one pseudo-terminal, as files.
fn terminal_pair() -> (OwnedFd, OwnedFd) {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
        .expect("a pseudo-terminal");
    grantpt(&master).expect("the side of the terminal");
    unlockpt(&master).expect("the side of the terminal");
    let name = ptsname(&master, Vec::new()).expect("the name of the side");
    let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
    let side = rustix::fs::open(name, flags, Mode::empty()).expect("the side opens");
    (master, side)
}

/// The keys of `dca` can come from one terminal, and its frames can go to a second
/// one. When the second one closes, no paint succeeds, and the message of that
/// error has no terminal to go to.
#[test]
fn an_error_with_no_terminal_for_its_message_gives_the_status_1() {
    // The first terminal stays open for the whole run.
    let (_keys, input) = terminal_pair();
    let (screen, output) = terminal_pair();
    let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_dca"));
    command
        .args(["--device", &one_device()])
        .args(["--interval", "250ms", "--window", WINDOW])
        .env("TERM", "xterm-256color")
        .stdin(input)
        .stdout(output.try_clone().expect("a copy of the side"))
        .stderr(output);
    let mut dca = Child(command.spawn().expect("dca starts"));
    // The command holds copies of the sides.
    drop(command);

    let (sender, first_frame) = channel();
    let mut screen = std::fs::File::from(screen);
    std::thread::spawn(move || {
        let mut shown = Vec::new();
        let mut chunk = [0_u8; 4096];
        while let Ok(read @ 1..) = screen.read(&mut chunk) {
            shown.extend(chunk.iter().take(read).copied());
            if String::from_utf8_lossy(&shown).contains(WINDOW) {
                break;
            }
        }
        // The terminal closes here, before the test gets this message.
        drop(screen);
        let _ = sender.send(shown);
    });
    let shown = first_frame
        .recv_timeout(RUN_LIMIT)
        .expect("the first frame");
    let shown = String::from_utf8_lossy(&shown);
    assert!(shown.contains(WINDOW), "no frame in {shown:?}");

    let deadline = Instant::now() + RUN_LIMIT;
    let status = loop {
        if let Some(status) = dca.0.try_wait().expect("the status of dca") {
            break status;
        }
        assert!(Instant::now() < deadline, "dca did not end");
        std::thread::sleep(END_POLL);
    };
    assert_eq!(status.code(), Some(1), "{status:?}");
}
