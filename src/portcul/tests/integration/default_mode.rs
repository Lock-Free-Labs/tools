//! What `portcul` does with no subcommand: a terminal gets the interactive table,
//! and each other standard output gets the list.

use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Instant;

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

use crate::support::{
    assert_has_row, portcul, ports_of, stdout_of, tcp_listener, two_tcp_ports, LOOPBACK,
};

/// A word of the help line. Only the interactive table draws it.
const HELP_WORD: &str = "navigate";

/// The start of the title of a table that shows only the ports of the command line.
const PORTS_TITLE: &str = "Ports:";

/// The key that exits the interactive table.
const QUIT_KEY: &[u8] = b"q";

/// The child has no terminal. An interactive table then stops with an error, and
/// it cannot change the terminal of the person who runs the test.
#[test]
fn a_pipe_gets_the_list() {
    let (_listener, port) = tcp_listener();

    let mut command = portcul(&[]);
    ttydetach::detach_from_terminal(&mut command);
    let output = command.output().expect("run portcul");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {errors}", output.status);

    let list = String::from_utf8(output.stdout).expect("the output is UTF-8");
    assert_has_row(&list, "TCP", &port);
}

/// The first port and the last port of the range are the port of one listener, and
/// the other listener has a port outside the range.
#[test]
fn a_pipe_gets_only_the_ports_of_the_command_line() {
    let (_listeners, [low, high]) = two_tcp_ports();

    for (ports, inside, outside) in [
        (low.to_string(), low, high),
        (format!("{low}-{low}"), low, high),
        (format!("{}-{high}", low + 1), high, low),
    ] {
        let mut command = portcul(&[&ports]);
        ttydetach::detach_from_terminal(&mut command);
        let output = command.output().expect("run portcul");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{ports}: {}: {errors}",
            output.status
        );

        let list = String::from_utf8(output.stdout).expect("the output is UTF-8");
        let shown = ports_of(&list);
        assert!(shown.contains(&inside), "{ports} hides {inside}:\n{list}");
        assert!(
            !shown.contains(&outside),
            "{ports} shows {outside}:\n{list}"
        );
    }
}

/// A subcommand does not read the ports of the table. A `portcul` that ignores them
/// with no message can stop a process that the person did not select.
#[test]
fn ports_before_a_subcommand_are_refused() {
    let (_listener, port) = tcp_listener();

    for subcommand in ["list", "kill"] {
        let output = portcul(&["3000-3999", subcommand, &port])
            .output()
            .expect("run portcul");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{subcommand}: {errors}");
        assert!(
            errors.contains("`3000-3999`") && errors.contains(&format!("`portcul {subcommand} ")),
            "{subcommand}: {errors}"
        );
        assert!(output.stdout.is_empty(), "{subcommand} ran");
    }
}

/// An option of the table before a subcommand changes nothing, and it is not an
/// error.
#[test]
fn an_option_before_a_subcommand_is_accepted() {
    let (_listener, port) = tcp_listener();
    let list = stdout_of(&["--refresh", "1", "list", &port]);
    assert_has_row(&list, "TCP", &port);
}

#[test]
fn a_terminal_gets_the_interactive_table() {
    let shown = table_on_a_terminal(&[]);
    assert!(!shown.contains(PORTS_TITLE), "{shown:?}");
}

#[test]
fn a_terminal_gets_the_interactive_table_of_the_ports_of_the_command_line() {
    let (_listener, port) = tcp_listener();
    let shown = table_on_a_terminal(&[&port]);
    assert!(shown.contains(PORTS_TITLE), "{shown:?}");
    assert!(shown.contains(&port), "{shown:?}");
    // The title and the message of an empty table hold the port too. Only the row of
    // the listener holds its address.
    assert!(shown.contains(LOOPBACK), "{shown:?}");
}

/// Runs `portcul` with `arguments` on a pseudo-terminal until it shows the
/// interactive table, and then exits it with [`QUIT_KEY`]. Gives each byte that
/// `portcul` wrote, as text.
///
/// # Panics
///
/// Panics when `portcul` shows no interactive table, or when the key does not exit
/// it.
#[track_caller]
fn table_on_a_terminal(arguments: &[&str]) -> String {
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
    command.args(arguments);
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

    let shown = String::from_utf8_lossy(&shown).into_owned();
    assert_eq!(first, End::Found, "no interactive table: {shown:?}");
    assert_eq!(last, End::Closed, "`q` must exit the table: {shown:?}");
    assert!(status.success(), "{status:?}: {shown:?}");
    shown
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
