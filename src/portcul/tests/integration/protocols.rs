//! `portcul list` shows a UDP port, and `portcul kill` never offers its process.

use std::net::UdpSocket;
use std::process::Stdio;

/// Runs `portcul` with `arguments`, and gives its standard output.
///
/// The standard input is empty. An empty answer cancels `portcul kill`, thus no
/// run sends a signal.
fn stdout_of(arguments: &[&str]) -> String {
    let output = childenv::fixture_command(env!("CARGO_BIN_EXE_portcul"))
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .expect("run portcul");
    String::from_utf8(output.stdout).expect("the output is UTF-8")
}

/// A different process can listen on the TCP port of the same number. Thus the
/// test reads only the text of the UDP port, and not the exit status.
#[test]
fn list_shows_a_udp_port_and_kill_does_not_offer_it() {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("bind a UDP port");
    let address = socket.local_addr().expect("the socket has an address");
    let port = address.port().to_string();
    let udp_line_end = format!(" UDP {address}\n");

    let list = stdout_of(&["list", &port]);
    assert!(list.contains(&udp_line_end), "{list}");

    let kill = stdout_of(&["kill", &port]);
    assert!(!kill.contains("UDP"), "{kill}");
}
