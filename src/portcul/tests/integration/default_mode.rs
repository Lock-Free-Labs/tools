//! What `portcul` does with no subcommand: a terminal gets the interactive table,
//! and each other standard output gets the list.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Instant;

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

use crate::support::{portcul, rows_of};

/// A word of the help line. Only the interactive table draws it.
const HELP_WORD: &str = "navigate";

/// The key that exits the interactive table.
const QUIT_KEY: &[u8] = b"q";

/// The child has no terminal. An interactive table then stops with an error, and
/// it cannot change the terminal of the person who runs the test.
#[test]
fn a_pipe_gets_the_list() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a TCP port");
    let port = listener
        .local_addr()
        .expect("the address")
        .port()
        .to_string();

    let mut command = portcul(&[]);
    ttydetach::detach_from_terminal(&mut command);
    let output = command.output().expect("run portcul");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {errors}", output.status);

    let list = String::from_utf8(output.stdout).expect("the output is UTF-8");
    assert!(
        rows_of(&list)
            .iter()
            .any(|row| row.port == port && row.protocol == "TCP" && row.address == "127.0.0.1"),
        "{list}"
    );
}

#[test]
fn a_terminal_gets_the_interactive_table() {
    let terminal = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("the pseudo-terminal opens");
    #[expect(
        clippy::disallowed_methods,
        reason = "portable-pty has no entrance in childenv, so the loop below applies its rule by name"
    )]
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_portcul"));
    for name in childenv::inherited_git_variables(childenv::InheritedGitEnvironment::ShedEverything)
    {
        command.env_remove(name);
    }
    command.env("TERM", "xterm-256color");
    let mut child = terminal
        .slave
        .spawn_command(command)
        .expect("portcul starts on the pseudo-terminal");
    drop(terminal.slave);
    let mut keys = terminal.master.take_writer().expect("a writer");
    let mut reader = terminal.master.try_clone_reader().expect("a reader");
    let (sender, chunks) = channel();
    thread::spawn(move || {
        let mut chunk = [0_u8; 4096];
        while let Ok(read @ 1..) = reader.read(&mut chunk) {
            if sender.send(chunk[..read].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut shown = Vec::new();
    let first = read_until(&chunks, &mut shown, |text| text.contains(HELP_WORD));
    // The write fails if `portcul` ended already, and the asserts report that.
    let _ = keys.write_all(QUIT_KEY).and_then(|()| keys.flush());
    let last = read_until(&chunks, &mut shown, |_| false);
    // Each assert comes after the end of the child, thus no failure leaves it.
    if last != End::Closed {
        let _ = child.kill();
    }
    let status = child.wait().expect("portcul ends");

    let shown = String::from_utf8_lossy(&shown);
    assert_eq!(first, End::Found, "no interactive table: {shown:?}");
    assert_eq!(last, End::Closed, "`q` must exit the table: {shown:?}");
    assert!(status.success(), "{status:?}: {shown:?}");
}

/// Why [`read_until`] stopped.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// The text is complete.
    Found,
    /// The terminal closed, because `portcul` ended.
    Closed,
    /// The time limit passed before the text was complete.
    TimedOut,
}

/// Adds the output of the terminal to `shown` until `is_complete` accepts the
/// text.
///
/// One time limit covers the whole call, because an idle table writes some bytes
/// at each refresh.
fn read_until(
    chunks: &Receiver<Vec<u8>>,
    shown: &mut Vec<u8>,
    is_complete: impl Fn(&str) -> bool,
) -> End {
    let deadline = Instant::now() + testwait::EVENT_BOUND;
    while !is_complete(&String::from_utf8_lossy(shown)) {
        match chunks.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(chunk) => shown.extend(chunk),
            Err(RecvTimeoutError::Disconnected) => return End::Closed,
            Err(RecvTimeoutError::Timeout) => return End::TimedOut,
        }
    }
    End::Found
}
