//! The table that `portcul` prints and then exits, and the lines that
//! `portcul kill` keeps.

use std::net::TcpListener;

use crate::support::{rows_of, stdout_of};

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
