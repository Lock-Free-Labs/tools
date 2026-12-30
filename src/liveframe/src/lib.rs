//! The shared parts of a tool that shows a text frame and draws it again.
//!
//! Such a tool prints one frame into a pipe, and it owns the screen on a
//! terminal. On the terminal, it paints its frame again when the frame changes,
//! and it reads the keys and the resizes. This crate holds the parts that do not
//! depend on the content of the frame.
//!
//! The tool keeps its own loop, its own timers, and its own events. It enters the
//! screen through the crate `altscreen`, and it takes the size of its frame from
//! the crate `termwindow`.

use std::io::{self, IsTerminal as _, Write};
use std::ops::ControlFlow;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use crossterm::cursor::MoveTo;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::queue;
use crossterm::terminal::{Clear, ClearType};

use crate::terminal::{EarlyResize, Terminal};

mod terminal;

/// Tells if a tool prints one frame or shows a live frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Print one frame, and end.
    OneShot,
    /// Own the screen, and paint the frame again until the user quits.
    Live,
}

/// Gives the mode of a run.
///
/// The mode is [`Mode::OneShot`] when `force_one_shot` is true, or when standard
/// output is not a terminal. A pipe, a file, and a wrapper such as `viddy(1)` have
/// no screen that the tool can own.
#[must_use]
pub fn decide_mode(force_one_shot: bool, stdout_is_tty: bool) -> Mode {
    if force_one_shot || !stdout_is_tty {
        Mode::OneShot
    } else {
        Mode::Live
    }
}

/// Paints a text frame on a screen that the tool owns.
///
/// The painter keeps the frame that is on the screen, thus a tool can give it each
/// frame, also a frame that did not change.
#[derive(Debug, Default)]
pub struct Painter {
    /// The frame on the screen, or `None` when nothing says what the screen
    /// shows: before the first paint, after [`Painter::force_next`], and after a
    /// paint that failed.
    displayed: Option<String>,
}

impl Painter {
    /// Gives a painter that knows no frame, thus its first paint always paints.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Paints `frame` on `out` in place of the frame that is there, and tells if
    /// it painted. A frame that is on the screen already is not painted again.
    ///
    /// The paint moves the cursor home and clears the whole screen first, thus a
    /// short frame leaves no text of a taller one. Raw mode moves a bare `\n` down
    /// and not back to the first column, thus each `\n` goes out as `\r\n`.
    ///
    /// # Errors
    ///
    /// Gives the error of `out`. The next call then paints, also an equal frame,
    /// because the screen can hold a part of this one.
    pub fn paint(&mut self, out: &mut impl Write, frame: &str) -> io::Result<bool> {
        if self.displayed.as_deref() == Some(frame) {
            return Ok(false);
        }
        self.displayed = None;
        queue!(out, MoveTo(0, 0), Clear(ClearType::All))?;
        out.write_all(frame.replace('\n', "\r\n").as_bytes())?;
        out.flush()?;
        self.displayed = Some(frame.to_owned());
        Ok(true)
    }

    /// Makes the next [`paint`](Self::paint) paint, also when its frame is equal to
    /// the frame on the screen. Call it after a resize, because the terminal then
    /// moved the text that was there.
    pub fn force_next(&mut self) {
        self.displayed = None;
    }
}

/// Tells if `event` is a press of `q`, `Esc` or Ctrl-C.
///
/// Some terminals also report the release of a key. A release is never a quit.
#[must_use]
pub fn is_quit_key(event: &KeyEvent) -> bool {
    if event.kind == KeyEventKind::Release {
        return false;
    }
    match event.code {
        KeyCode::Char('q') | KeyCode::Esc => true,
        KeyCode::Char('c') => event.modifiers.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}

/// What the reader does with one event of the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forward<E> {
    /// Read the next event.
    Skip,
    /// Send this event to the loop of the tool, and read the next one.
    Send(E),
    /// Send this event, and read no more. The keys that come after it stay for the
    /// program that owns the terminal next.
    SendAndStop(E),
}

/// Starts a thread that reads the events of the terminal, and that sends to `tx`
/// what `forward` gives.
///
/// Call the function before the tool reads the size of the terminal for its first
/// frame. Then each later resize gives an event.
///
/// No call of this function waits for the terminal on the thread of the caller.
/// Thus typed-ahead bytes that give no event do not delay the first frame.
///
/// The reader stops as [`forward_events`] does. It also stops when the terminal
/// closes, also when the parent set `SIGHUP` to ignore. A second thread looks for
/// that close each second. When the reader stops, it sends `end` to `tx` one time,
/// and then it drops `tx` and `forward`. Thus the loop of the tool gets `end`, also
/// when the tool holds more senders.
///
/// After the terminal closes, the first thread can stay in a read of `crossterm`
/// that uses one CPU core. Thus end the process soon after the loop.
///
/// A reader that cannot start stops in the same way. Keep the value that the
/// function gives, and call [`EventReader::finish`] after the loop.
pub fn spawn_event_reader<E: Send + 'static>(
    tx: Sender<E>,
    end: E,
    forward: impl Fn(Event) -> Forward<E> + Send + 'static,
) -> EventReader {
    let early = EarlyResize::register();
    let (failed, failure) = mpsc::channel();
    thread::spawn(move || read_events(early, tx, end, forward, failed));
    EventReader(failure)
}

/// The reader that [`spawn_event_reader`] started.
#[derive(Debug)]
#[must_use = "call `finish` after the loop, else a reader that cannot start gives no message"]
pub struct EventReader(Receiver<io::Error>);

impl EventReader {
    /// Tells if the reader could read the keys. Call it after the loop of the tool
    /// ended.
    ///
    /// # Errors
    ///
    /// Gives an error when `crossterm` could not read the keys at all. It gives
    /// `Ok` when the terminal closed, when the loop ended, or after
    /// [`Forward::SendAndStop`].
    pub fn finish(self) -> io::Result<()> {
        self.0.try_recv().map_or(Ok(()), Err)
    }
}

/// The sender, the `forward`, and the end event of a reader, or `None` after the end
/// of the reader.
///
/// The thread that reads and the thread that looks for a closed terminal share it.
/// Each of the two can end the reader.
struct Outlet<E, F>(Mutex<Option<(Sender<E>, F, E)>>);

impl<E, F: Fn(Event) -> Forward<E>> Outlet<E, F> {
    fn lock(&self) -> MutexGuard<'_, Option<(Sender<E>, F, E)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does the step of the reader for `event`, and tells if the reader goes on.
    fn forward(&self, event: Event) -> ControlFlow<()> {
        match &*self.lock() {
            Some((tx, forward, _)) => forward_one(event, tx, forward),
            None => ControlFlow::Break(()),
        }
    }

    /// Sends the end event, and drops the sender and the `forward`. Only the first
    /// call does this.
    fn close(&self) {
        // The send and the drop of `forward` run after the lock is free.
        let parts = self.lock().take();
        if let Some((tx, _forward, end)) = parts {
            // The send fails when the loop ended already.
            let _ = tx.send(end);
        }
    }
}

/// Closes its outlet at its drop, thus also when the thread of the reader panics.
struct CloseOnDrop<E, F: Fn(Event) -> Forward<E>>(Arc<Outlet<E, F>>);

impl<E, F: Fn(Event) -> Forward<E>> Drop for CloseOnDrop<E, F> {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// The work of the thread of [`spawn_event_reader`]. `early` saw each resize from
/// the call of that function.
fn read_events<E, F>(
    early: EarlyResize,
    tx: Sender<E>,
    end: E,
    forward: F,
    failed: Sender<io::Error>,
) where
    E: Send + 'static,
    F: Fn(Event) -> Forward<E> + Send + 'static,
{
    let reader = CloseOnDrop(Arc::new(Outlet(Mutex::new(Some((tx, forward, end))))));
    // This thread can be in a read of `crossterm` that never returns, thus a second
    // thread looks for the close. It gets its terminal before the first read.
    if let Ok(terminal) = Terminal::open() {
        let outlet = Arc::clone(&reader.0);
        thread::spawn(move || {
            if terminal.wait_for_close().is_ok() {
                outlet.close();
            }
        });
    }
    // The first look at the terminal registers the handler of `crossterm` for a
    // resize. It can block on bytes that give no event. It fails when `crossterm`
    // cannot start its reader.
    let look = crossterm::event::poll(Duration::ZERO);
    let resized = early.unregister_and_take();
    if let Err(error) = look {
        // The error is in its channel before `reader` sends the end event.
        let _ = failed.send(cannot_read_keys(&error, io::stdin().is_terminal()));
        return;
    }
    if resized {
        // The resize came before that handler, thus `crossterm` does not report it. A
        // resize that both handlers saw gives two events, which does no harm.
        if let Some((columns, rows)) = termsize::controlling_size() {
            if reader.0.forward(Event::Resize(columns, rows)).is_break() {
                return;
            }
        }
    }
    // The read holds no lock.
    while let Ok(event) = crossterm::event::read() {
        if reader.0.forward(event).is_break() {
            return;
        }
    }
}

/// Gives the error of a reader that cannot start, with the step for the person.
///
/// A standard input that is not a terminal is a known cause. Each tool that uses
/// this crate has the flag `--one-shot`.
fn cannot_read_keys(error: &io::Error, stdin_is_terminal: bool) -> io::Error {
    let step = if stdin_is_terminal {
        "The standard input is a terminal, thus the cause is not known. Use `--one-shot` to print \
         one frame, which reads no key."
    } else {
        "The standard input is not a terminal. Start the tool with no redirect of its standard \
         input, or use `--one-shot` to print one frame."
    };
    io::Error::new(
        error.kind(),
        format!("cannot read the keys of the terminal: {error}\n\n{step}"),
    )
}

/// Reads events from `source` on this thread, and sends to `tx` what `forward`
/// gives.
///
/// The function returns after a [`Forward::SendAndStop`], when a send fails because
/// the loop of the tool ended, or when `source` gives an error because the terminal
/// is gone. A test gives a `source` of its own, thus it needs no terminal.
pub fn forward_events<E>(
    mut source: impl FnMut() -> io::Result<Event>,
    tx: &Sender<E>,
    forward: impl Fn(Event) -> Forward<E>,
) {
    while let Ok(event) = source() {
        if forward_one(event, tx, &forward).is_break() {
            return;
        }
    }
}

/// Sends to `tx` what `forward` gives for `event`, and tells if the reader goes on.
fn forward_one<E>(
    event: Event,
    tx: &Sender<E>,
    forward: &impl Fn(Event) -> Forward<E>,
) -> ControlFlow<()> {
    let (event, is_last) = match forward(event) {
        Forward::Skip => return ControlFlow::Continue(()),
        Forward::Send(event) => (event, false),
        Forward::SendAndStop(event) => (event, true),
    };
    if tx.send(event).is_err() || is_last {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::mpsc;

    use super::*;

    /// The bytes that move the cursor home and clear the screen.
    const HOME_AND_CLEAR: &str = "\x1b[1;1H\x1b[2J";

    /// A screen that keeps each byte, counts each flush, and can refuse a write.
    #[derive(Default)]
    struct Screen {
        bytes: Vec<u8>,
        flushes: usize,
        broken: bool,
    }

    impl Screen {
        /// Gives the bytes since the last call.
        fn take(&mut self) -> String {
            String::from_utf8(std::mem::take(&mut self.bytes)).expect("the bytes are text")
        }
    }

    impl Write for Screen {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.broken {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    #[test]
    fn a_paint_goes_home_clears_and_writes_each_line_from_the_first_column() {
        let mut screen = Screen::default();
        let painted = Painter::new()
            .paint(&mut screen, "one\ntwo\n")
            .expect("paint");

        assert!(painted, "the first frame must be painted");
        assert_eq!(screen.take(), format!("{HOME_AND_CLEAR}one\r\ntwo\r\n"));
        assert!(
            screen.flushes > 0,
            "a frame in a buffer is not on the screen"
        );
    }

    #[test]
    fn the_first_paint_paints_an_empty_frame() {
        let mut screen = Screen::default();
        let painted = Painter::new().paint(&mut screen, "").expect("paint");

        assert!(painted, "the text of the shell can be on the screen");
        assert_eq!(screen.take(), HOME_AND_CLEAR);
    }

    #[test]
    fn a_frame_that_did_not_change_writes_no_byte() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "frame").expect("paint");
        screen.take();

        assert!(!painter.paint(&mut screen, "frame").expect("paint"));
        assert_eq!(screen.take(), "");
    }

    #[test]
    fn a_frame_that_changed_is_painted() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "old").expect("paint");
        screen.take();

        assert!(painter.paint(&mut screen, "new").expect("paint"));
        assert_eq!(screen.take(), format!("{HOME_AND_CLEAR}new"));
        assert!(
            painter.paint(&mut screen, "old").expect("paint"),
            "the painter compares with the last frame, and not with an earlier one",
        );
    }

    #[test]
    fn force_next_paints_an_equal_frame_one_time() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "frame").expect("paint");
        screen.take();

        painter.force_next();
        assert!(painter.paint(&mut screen, "frame").expect("paint"));
        assert_eq!(screen.take(), format!("{HOME_AND_CLEAR}frame"));
        assert!(
            !painter.paint(&mut screen, "frame").expect("paint"),
            "force_next is for one paint",
        );
    }

    #[test]
    fn a_paint_that_failed_makes_the_next_one_paint() {
        let mut screen = Screen::default();
        let mut painter = Painter::new();
        painter.paint(&mut screen, "frame").expect("paint");
        screen.take();

        screen.broken = true;
        painter
            .paint(&mut screen, "other")
            .expect_err("the screen refuses the write");
        screen.broken = false;

        assert!(
            painter.paint(&mut screen, "frame").expect("paint"),
            "the screen can hold a part of the frame that failed",
        );
    }

    #[test]
    fn only_a_terminal_with_no_one_shot_flag_gets_a_live_frame() {
        let table = [
            // force_one_shot, stdout_is_tty, the mode
            (false, true, Mode::Live),
            (true, true, Mode::OneShot),
            (false, false, Mode::OneShot),
            (true, false, Mode::OneShot),
        ];
        for (force_one_shot, stdout_is_tty, mode) in table {
            assert_eq!(
                decide_mode(force_one_shot, stdout_is_tty),
                mode,
                "force_one_shot={force_one_shot}, stdout_is_tty={stdout_is_tty}",
            );
        }
    }

    /// A key with a modifier and a kind.
    fn key(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> KeyEvent {
        KeyEvent::new_with_kind(code, modifiers, kind)
    }

    #[test]
    fn a_press_of_q_esc_or_ctrl_c_is_a_quit() {
        for (code, modifiers) in [
            (KeyCode::Char('q'), KeyModifiers::NONE),
            (KeyCode::Esc, KeyModifiers::NONE),
            (KeyCode::Char('c'), KeyModifiers::CONTROL),
            (
                KeyCode::Char('c'),
                KeyModifiers::CONTROL.union(KeyModifiers::SHIFT),
            ),
        ] {
            assert!(
                is_quit_key(&key(code, modifiers, KeyEventKind::Press)),
                "{code:?} with {modifiers:?}",
            );
        }
    }

    #[test]
    fn a_release_is_never_a_quit() {
        for (code, modifiers) in [
            (KeyCode::Char('q'), KeyModifiers::NONE),
            (KeyCode::Esc, KeyModifiers::NONE),
            (KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            assert!(
                !is_quit_key(&key(code, modifiers, KeyEventKind::Release)),
                "{code:?} with {modifiers:?}",
            );
        }
    }

    #[test]
    fn each_other_key_is_not_a_quit() {
        for (code, modifiers) in [
            (KeyCode::Char('c'), KeyModifiers::NONE),
            (KeyCode::Char('c'), KeyModifiers::ALT),
            (KeyCode::Char('x'), KeyModifiers::NONE),
            (KeyCode::Char('d'), KeyModifiers::CONTROL),
            (KeyCode::Enter, KeyModifiers::NONE),
        ] {
            assert!(
                !is_quit_key(&key(code, modifiers, KeyEventKind::Press)),
                "{code:?} with {modifiers:?}",
            );
        }
    }

    /// The columns of a resize that the reader skips.
    const SKIP: u16 = 1;

    /// The columns of a resize that ends the reader.
    const STOP: u16 = 2;

    /// The end event of a reader of columns.
    const END: u16 = 3;

    /// Gives the columns of a resize to the loop, by the rule of the two constants.
    fn columns_of(event: Event) -> Forward<u16> {
        match event {
            Event::Resize(SKIP, _) => Forward::Skip,
            Event::Resize(STOP, _) => Forward::SendAndStop(STOP),
            Event::Resize(columns, _) => Forward::Send(columns),
            _ => Forward::Skip,
        }
    }

    /// Runs the reader on one resize for each of `columns`, and then on an error.
    /// Gives how many events the reader did not read.
    fn unread_after(columns: &[u16], tx: &Sender<u16>) -> usize {
        let mut events: VecDeque<Event> = columns
            .iter()
            .map(|columns| Event::Resize(*columns, 24))
            .collect();
        forward_events(
            || {
                events
                    .pop_front()
                    .ok_or_else(|| io::ErrorKind::BrokenPipe.into())
            },
            tx,
            columns_of,
        );
        events.len()
    }

    #[test]
    fn the_reader_sends_each_event_but_a_skipped_one_until_a_read_fails() {
        let (tx, rx) = mpsc::channel();

        assert_eq!(unread_after(&[80, SKIP, 90], &tx), 0);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [80, 90]);
    }

    #[test]
    fn the_reader_reads_nothing_after_send_and_stop() {
        let (tx, rx) = mpsc::channel();

        assert_eq!(unread_after(&[80, STOP, 90], &tx), 1);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [80, STOP]);
    }

    #[test]
    fn the_reader_stops_when_the_loop_is_gone() {
        let (tx, rx) = mpsc::channel();
        drop(rx);

        assert_eq!(
            unread_after(&[SKIP, 80, 90], &tx),
            1,
            "the first send that fails is the last read",
        );
    }

    #[test]
    fn a_failed_start_names_a_cause_only_for_a_redirected_standard_input() {
        let source = io::Error::new(io::ErrorKind::Unsupported, "the source of the test");
        let redirected = cannot_read_keys(&source, false);
        let on_terminal = cannot_read_keys(&source, true);

        for error in [&redirected, &on_terminal] {
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            let text = error.to_string();
            for part in [
                "cannot read the keys of the terminal",
                "the source of the test",
                "--one-shot",
            ] {
                assert!(text.contains(part), "no {part:?} in {text:?}");
            }
        }
        let text = redirected.to_string();
        assert!(
            text.contains("no redirect of its standard input"),
            "{text:?}"
        );
        let text = on_terminal.to_string();
        assert!(!text.contains("is not a terminal"), "{text:?}");
        assert!(text.contains("the cause is not known"), "{text:?}");
    }

    /// Marks the child half of a test on a terminal.
    #[cfg(unix)]
    const CHILD_MARKER: &str = "LIVEFRAME_TEST_CHILD";

    /// A signal with no handler is lost. Thus the handler of the resize must exist
    /// when the function returns, and not at some time after the start of the
    /// thread. The mask of the handled signals is that of the whole process, thus
    /// the test needs a process of its own, and a terminal for `crossterm`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_resize_after_the_start_of_the_reader_is_not_lost() {
        use gitscratch::testing::pty::Pty;
        use gitscratch::testing::{child_ran, run_child_half};

        if std::env::var_os(CHILD_MARKER).is_some() {
            let (tx, _rx) = mpsc::channel();
            let _keys = spawn_event_reader(tx, END, columns_of);
            let status = std::fs::read_to_string("/proc/self/status").expect("the status");
            let handled = status
                .lines()
                .find_map(|line| line.strip_prefix("SigCgt:"))
                .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
                .expect("the mask of the handled signals");
            assert_ne!(
                handled & (1 << (libc::SIGWINCH - 1)),
                0,
                "no handler of SIGWINCH in {handled:x}"
            );
            child_ran();
            return;
        }
        let terminal = Pty::open(80);
        let outcome = run_child_half(
            "tests::a_resize_after_the_start_of_the_reader_is_not_lost",
            |child| {
                child.env(CHILD_MARKER, "1");
                terminal.give_as_controlling_terminal(child);
            },
        );
        if let Err(report) = outcome {
            panic!("{report}");
        }
    }

    /// A pseudo-terminal whose side is the standard input of this process, in raw
    /// mode. Thus `crossterm` reads it. Call it only in the child half of a test.
    ///
    /// The test owns both ends. A drop of `master` closes the terminal.
    #[cfg(unix)]
    struct Keyboard {
        master: std::os::fd::OwnedFd,
        side: std::os::fd::OwnedFd,
    }

    #[cfg(unix)]
    impl Keyboard {
        fn open() -> Self {
            use rustix::fs::{Mode, OFlags};
            use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};

            let master =
                openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).expect("a pseudo-terminal");
            grantpt(&master).expect("the side of the terminal");
            unlockpt(&master).expect("the side of the terminal");
            let name = ptsname(&master, Vec::new()).expect("the name of the side");
            let side = rustix::fs::open(name, OFlags::RDWR | OFlags::NOCTTY, Mode::empty())
                .expect("the side opens");
            rustix::stdio::dup2_stdin(&side).expect("the side becomes standard input");
            crossterm::terminal::enable_raw_mode().expect("raw mode");
            Self { master, side }
        }

        /// Types `bytes`.
        fn type_keys(&self, bytes: &[u8]) {
            let written = rustix::io::write(&self.master, bytes).expect("the terminal takes keys");
            assert_eq!(written, bytes.len());
        }

        /// Types `bytes` before a reader starts, and waits until a reader can read
        /// them. A reader that runs already can take them before this look.
        fn type_ahead(&self, bytes: &[u8]) {
            use rustix::event::{poll, PollFd, PollFlags, Timespec};

            self.type_keys(bytes);
            let bound = Timespec::try_from(testwait::EVENT_BOUND).expect("a time limit");
            let mut side = [PollFd::new(&self.side, PollFlags::IN)];
            assert_eq!(poll(&mut side, Some(&bound)), Ok(1), "no key arrived");
        }
    }

    /// `crossterm` reads a terminal again and again until the bytes give an event.
    /// Bytes that give no event thus keep such a read until the next key. The tool
    /// must draw its first frame before that key.
    #[cfg(unix)]
    #[test]
    fn typed_ahead_bytes_with_no_event_do_not_stop_the_caller() {
        use gitscratch::testing::{child_ran, run_child_half};

        if std::env::var_os(CHILD_MARKER).is_some() {
            let keyboard = Keyboard::open();
            keyboard.type_ahead(b"\x1b[99~");
            let (returned, caller) = mpsc::channel();
            thread::spawn(move || {
                let (tx, _rx) = mpsc::channel();
                let _keys = spawn_event_reader(tx, END, columns_of);
                returned.send(()).expect("the test waits");
            });
            assert_eq!(
                caller.recv_timeout(testwait::EVENT_BOUND),
                Ok(()),
                "spawn_event_reader did not return"
            );
            child_ran();
            return;
        }
        let outcome = run_child_half(
            "tests::typed_ahead_bytes_with_no_event_do_not_stop_the_caller",
            |child| {
                child.env(CHILD_MARKER, "1");
            },
        );
        if let Err(report) = outcome {
            panic!("{report}");
        }
    }

    /// A resize can come after the call and before `crossterm` has its handler. The
    /// reader must report it. `crossterm` takes the size from `/dev/tty`, thus the
    /// child half needs a controlling terminal.
    #[cfg(unix)]
    #[test]
    fn a_resize_before_the_handler_of_crossterm_is_not_lost() {
        use gitscratch::testing::pty::Pty;
        use gitscratch::testing::{child_ran, run_child_half};

        if std::env::var_os(CHILD_MARKER).is_some() {
            let _keyboard = Keyboard::open();
            let early = EarlyResize::register();
            signal_hook::low_level::raise(signal_hook::consts::SIGWINCH).expect("the signal");
            let (tx, rx) = mpsc::channel();
            let (failed, _failure) = mpsc::channel();
            thread::spawn(move || read_events(early, tx, END, columns_of, failed));
            assert_eq!(rx.recv_timeout(testwait::EVENT_BOUND), Ok(80));
            child_ran();
            return;
        }
        let terminal = Pty::open(80);
        let outcome = run_child_half(
            "tests::a_resize_before_the_handler_of_crossterm_is_not_lost",
            |child| {
                child.env(CHILD_MARKER, "1");
                terminal.give_as_controlling_terminal(child);
            },
        );
        if let Err(report) = outcome {
            panic!("{report}");
        }
    }

    /// A closed terminal must end the reader, also when no `SIGHUP` arrives.
    /// `crossterm` reads a closed terminal again and again, and that read never
    /// returns. The loop of the tool gets the end event and then sees the closed
    /// channel, and a guard in `forward` sees its drop.
    #[cfg(unix)]
    #[test]
    fn a_closed_terminal_sends_the_end_event_and_drops_the_sender_and_the_forward() {
        use gitscratch::testing::{child_ran, run_child_half};

        /// Sends when it is dropped.
        struct SendOnDrop(Sender<()>);

        impl Drop for SendOnDrop {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }

        if std::env::var_os(CHILD_MARKER).is_some() {
            let keyboard = Keyboard::open();
            let (tx, rx) = mpsc::channel();
            let (dropped, at_drop) = mpsc::channel();
            let guard = SendOnDrop(dropped);
            let keys = spawn_event_reader(tx, KeyCode::Esc, move |event| {
                let _held_until_the_end = &guard;
                match event {
                    Event::Key(key) => Forward::Send(key.code),
                    _ => Forward::Skip,
                }
            });
            keyboard.type_keys(b"x");
            assert_eq!(
                rx.recv_timeout(testwait::EVENT_BOUND),
                Ok(KeyCode::Char('x'))
            );
            drop(keyboard.master);
            assert_eq!(rx.recv_timeout(testwait::EVENT_BOUND), Ok(KeyCode::Esc));
            assert_eq!(
                rx.recv_timeout(testwait::EVENT_BOUND),
                Err(mpsc::RecvTimeoutError::Disconnected),
                "the reader kept its sender"
            );
            assert_eq!(at_drop.recv_timeout(testwait::EVENT_BOUND), Ok(()));
            keys.finish()
                .expect("a closed terminal is not a failed start");
            child_ran();
            return;
        }
        let outcome = run_child_half(
            "tests::a_closed_terminal_sends_the_end_event_and_drops_the_sender_and_the_forward",
            |child| {
                child.env(CHILD_MARKER, "1");
            },
        );
        if let Err(report) = outcome {
            panic!("{report}");
        }
    }

    /// `crossterm` cannot start with no terminal. The loop of the tool gets the end
    /// event, and the tool must learn why.
    #[cfg(unix)]
    #[test]
    fn a_reader_that_cannot_start_sends_the_end_event_and_tells_why() {
        use std::process::Stdio;

        use gitscratch::testing::{child_ran, run_child_half};

        if std::env::var_os(CHILD_MARKER).is_some() {
            let (tx, rx) = mpsc::channel();
            let keys = spawn_event_reader(tx, END, columns_of);
            assert_eq!(rx.recv_timeout(testwait::EVENT_BOUND), Ok(END));
            let message = keys
                .finish()
                .expect_err("the reader could not start")
                .to_string();
            for part in [
                "cannot read the keys of the terminal",
                "no redirect of its standard input",
                "--one-shot",
            ] {
                assert!(message.contains(part), "no {part:?} in {message:?}");
            }
            child_ran();
            return;
        }
        let outcome = run_child_half(
            "tests::a_reader_that_cannot_start_sends_the_end_event_and_tells_why",
            |child| {
                child.env(CHILD_MARKER, "1").stdin(Stdio::null());
                ttydetach::detach_from_terminal(child);
            },
        );
        if let Err(report) = outcome {
            panic!("{report}");
        }
    }
}
