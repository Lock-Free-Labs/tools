//! `portcul list` shows a UDP port, and `portcul kill` never offers its process.

use std::net::UdpSocket;

use crate::support::{rows_of, stdout_of};

/// A different process can listen on the TCP port of the same number. Thus the
/// test reads only the row of the UDP port, and not the exit status.
#[test]
fn list_shows_a_udp_port_and_kill_does_not_offer_it() {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("bind a UDP port");
    let address = socket.local_addr().expect("the socket has an address");
    let port = address.port().to_string();

    let list = stdout_of(&["list", &port]);
    assert!(
        rows_of(&list)
            .iter()
            .any(|row| row.port == port && row.protocol == "UDP" && row.address == "127.0.0.1"),
        "{list}"
    );

    let kill = stdout_of(&["kill", &port]);
    assert!(!kill.contains("UDP"), "{kill}");
}
