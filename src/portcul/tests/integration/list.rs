//! The table that `portcul` prints and then exits, and the lines that
//! `portcul kill` keeps.

use std::net::TcpListener;
use std::process::{Output, Stdio};

use crate::support::{portcul, rows_of, stdout_of};

/// The test takes a port of its own, and a filter for that port. Thus no
/// different process changes the rows, but one on a different address can add
/// one.
#[test]
fn list_prints_the_table_with_the_row_of_a_tcp_listener() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a TCP port");
    let port = listener
        .local_addr()
        .expect("the address")
        .port()
        .to_string();

    let list = stdout_of(&["list", &port]);
    assert!(
        rows_of(&list)
            .iter()
            .any(|row| row.port == port && row.protocol == "TCP" && row.address == "127.0.0.1"),
        "{list}"
    );
}

/// The process of the preview is this test. The empty standard input of
/// [`stdout_of`] is not a `y`, thus `kill` sends no signal.
#[test]
fn the_preview_of_kill_keeps_its_lines() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a TCP port");
    let address = listener.local_addr().expect("the address");

    let kill = stdout_of(&["kill", &address.port().to_string()]);
    let line_end = format!(" TCP {address}");
    assert!(
        kill.lines()
            .any(|line| line.starts_with("  PID ") && line.ends_with(&line_end)),
        "{kill}"
    );
    assert!(!kill.contains("Process"), "{kill}");
}

/// Runs `portcul list <port>` with the standard output `stdout`.
fn list_into(stdout: impl Into<Stdio>, port: &str) -> Output {
    portcul(&["list", port])
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .expect("start portcul")
        .wait_with_output()
        .expect("portcul ends")
}

/// `portcul list | head -1` can close the pipe before `portcul` writes. Here the
/// pipe has no reader from the start, thus each run gives the same result.
#[test]
fn a_closed_pipe_ends_the_list_with_no_error() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a TCP port");
    let port = listener
        .local_addr()
        .expect("the address")
        .port()
        .to_string();
    let (reader, writer) = std::io::pipe().expect("the system gives a pipe");
    drop(reader);

    let output = list_into(writer, &port);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {errors}", output.status);
    assert_eq!(errors, "");
}

/// Each other failed write leaves an incomplete list, thus it is an error. Linux
/// has a file that is always full.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_fails_the_list_with_a_message() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a TCP port");
    let port = listener
        .local_addr()
        .expect("the address")
        .port()
        .to_string();
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .expect("Linux has /dev/full");

    let output = list_into(full, &port);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("cannot write the list"), "{errors}");
}
