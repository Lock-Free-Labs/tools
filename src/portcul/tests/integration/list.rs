//! The table that `portcul` prints and then exits, and the lines that
//! `portcul kill` keeps.

use std::process::{Output, Stdio};

use crate::support::{assert_has_row, portcul, ports_of, stdout_of, tcp_listener, LOOPBACK};

/// The test takes a port of its own, and a filter for that port. Thus no
/// different process changes the rows, but one on a different address can add
/// one.
#[test]
fn list_prints_the_table_with_the_row_of_a_tcp_listener() {
    let (_listener, port) = tcp_listener();

    let list = stdout_of(&["list", &port]);
    assert_has_row(&list, "TCP", &port);
}

/// The first port and the last port of a range are in the range.
#[test]
fn list_with_a_range_shows_a_port_at_each_end_of_the_range() {
    let (_listener, port) = tcp_listener();
    let number: u16 = port.parse().expect("the port is a number");
    let below = number - 1;
    let above = number.saturating_add(1);

    for range in [
        format!("{port}-{port}"),
        format!("{below}-{port}"),
        format!("{port}-{above}"),
        "0-65535".to_string(),
    ] {
        let list = stdout_of(&["list", &range]);
        assert_has_row(&list, "TCP", &port);
    }
}

/// Each range holds the port of one of two listeners, and the other port is
/// directly outside an end of the range.
#[test]
fn list_with_a_range_shows_no_port_outside_the_range() {
    let (_first, one) = tcp_listener();
    let (_second, other) = tcp_listener();
    let mut ports = [one, other].map(|port| port.parse::<u16>().expect("the port is a number"));
    ports.sort_unstable();
    let [low, high] = ports;

    for (range, inside, outside) in [
        (format!("{low}-{}", high - 1), low, high),
        (format!("{}-{high}", low + 1), high, low),
    ] {
        let list = stdout_of(&["list", &range]);
        let shown = ports_of(&list);
        assert!(shown.contains(&inside), "{range} hides {inside}:\n{list}");
        assert!(
            !shown.contains(&outside),
            "{range} shows {outside}:\n{list}"
        );
    }
}

/// Port 0 is the port of no socket, thus this list is always empty.
#[test]
fn a_list_with_no_row_names_the_ports_and_fails() {
    for (ports, message) in [
        ("0", "No processes found on port 0\n"),
        ("0-0", "No processes found on port 0\n"),
    ] {
        let output = portcul(&["list", ports]).output().expect("run portcul");
        assert_eq!(String::from_utf8_lossy(&output.stderr), message, "{ports}");
        assert_eq!(output.status.code(), Some(1), "{ports}");
        assert!(output.stdout.is_empty(), "{ports}");
    }
}

/// The process of the preview is this test. The empty standard input of
/// [`stdout_of`] is not a `y`, thus `kill` sends no signal.
#[test]
fn the_preview_of_kill_keeps_its_lines() {
    let (_listener, port) = tcp_listener();

    let kill = stdout_of(&["kill", &port]);
    let line_end = format!(" TCP {LOOPBACK}:{port}");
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
    let (_listener, port) = tcp_listener();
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
    let (_listener, port) = tcp_listener();
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .expect("Linux has /dev/full");

    let output = list_into(full, &port);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("cannot write the list"), "{errors}");
}
