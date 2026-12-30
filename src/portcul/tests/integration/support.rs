//! What the test files of this target share.

use std::net::TcpListener;
use std::process::{Command, Stdio};

/// The name of each column of the table, in order.
const COLUMNS: [&str; 5] = ["Port", "Proto", "PID", "Process", "Address"];

/// The address that each test listens on.
pub const LOOPBACK: &str = "127.0.0.1";

/// Gives the command that runs `portcul` with `arguments` and an empty standard
/// input.
///
/// An empty answer cancels `portcul kill`, thus no run sends a signal.
pub fn portcul(arguments: &[&str]) -> Command {
    let mut command = childenv::fixture_command(env!("CARGO_BIN_EXE_portcul"));
    command.args(arguments).stdin(Stdio::null());
    command
}

/// Runs `portcul` with `arguments`, and gives its standard output.
pub fn stdout_of(arguments: &[&str]) -> String {
    let output = portcul(arguments).output().expect("run portcul");
    String::from_utf8(output.stdout).expect("the output is UTF-8")
}

/// Binds a TCP port on [`LOOPBACK`] that the system selects. Gives the listener
/// and the number of the port as text.
///
/// The port stays open only while the caller holds the listener.
pub fn tcp_listener() -> (TcpListener, String) {
    let listener = TcpListener::bind((LOOPBACK, 0)).expect("bind a TCP port");
    let port = listener
        .local_addr()
        .expect("the address")
        .port()
        .to_string();
    (listener, port)
}

/// Binds two TCP ports as [`tcp_listener`] does. Gives the two listeners, and the
/// numbers of their ports, the lower one first.
pub fn two_tcp_ports() -> ([TcpListener; 2], [u16; 2]) {
    let (first, one) = tcp_listener();
    let (second, other) = tcp_listener();
    let mut ports = [one, other].map(|port| port.parse().expect("the port is a number"));
    ports.sort_unstable();
    ([first, second], ports)
}

/// Asserts that `table` has a row with `port`, `protocol`, and the address
/// [`LOOPBACK`].
///
/// # Panics
///
/// Panics when no row has these values, and for each table that is not correct:
/// the first line is not the header, or a row has too few values.
#[track_caller]
pub fn assert_has_row(table: &str, protocol: &str, port: &str) {
    assert!(
        rows_of(table)
            .iter()
            .any(|row| row.port == port && row.protocol == protocol && row.address == LOOPBACK),
        "no row has {protocol} {LOOPBACK}:{port}:\n{table}"
    );
}

/// Gives the number of the port of each row of `table`, from top to bottom.
///
/// `portcul` prints no header when it finds no row, thus an empty text gives no
/// number.
///
/// # Panics
///
/// Panics for each table that is not correct, and for a port that is not a
/// number.
#[track_caller]
pub fn ports_of(table: &str) -> Vec<u16> {
    if table.is_empty() {
        return Vec::new();
    }
    rows_of(table)
        .iter()
        .map(|row| row.port.parse().expect("the port is a number"))
        .collect()
}

/// The values of one row of the table that a test reads.
struct Row {
    /// The number of the port.
    port: String,
    /// The protocol of the port.
    protocol: String,
    /// The address, with no port.
    address: String,
}

/// Gives the rows below the header of `table`.
///
/// A process name can hold a space, thus the function reads the address from the
/// end of the row.
///
/// # Panics
///
/// Panics when the first line of `table` is not the header, or when a row has too
/// few values.
fn rows_of(table: &str) -> Vec<Row> {
    let mut lines = table.lines();
    let header: Vec<&str> = lines.next().unwrap_or("").split_whitespace().collect();
    assert_eq!(
        header, COLUMNS,
        "the first line is not the header:\n{table}"
    );
    lines
        .map(|line| {
            let values: Vec<&str> = line.split_whitespace().collect();
            let [port, protocol, _pid, .., address] = values[..] else {
                panic!("the row {line:?} has too few values:\n{table}");
            };
            Row {
                port: port.to_string(),
                protocol: protocol.to_string(),
                address: address.to_string(),
            }
        })
        .collect()
}
