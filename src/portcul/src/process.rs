use anyhow::Context;
use listeners::{Listener, Protocol, SocketState};
use std::fmt;
use unicode_width::UnicodeWidthStr;

use crate::port_range::PortRange;

/// A process ID, wrapping the raw `u32` from the `listeners` crate.
///
/// Prevents accidentally mixing up PIDs with other `u32` values (port numbers,
/// array indices, etc.) at the type level.
///
/// Construction validates that the value is in `1..=i32::MAX` (the positive
/// range of the POSIX `pid_t` type). This refuses `kill(0, sig)`, which signals
/// the process group of the caller, and `kill(-1, sig)`, which signals every
/// process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pid(u32);

/// Error returned when a PID value is outside `1..=i32::MAX`.
#[derive(Debug, Clone)]
pub struct PidRangeError(u32);

impl fmt::Display for PidRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 0 {
            write!(
                f,
                "PID 0 is not one process (POSIX kill() would signal the whole process group)"
            )
        } else {
            write!(
                f,
                "PID {} exceeds maximum valid value {} (would wrap to negative in POSIX kill())",
                self.0,
                i32::MAX
            )
        }
    }
}

impl std::error::Error for PidRangeError {}

impl Pid {
    /// Returns the raw `u32` value.
    pub fn as_u32(self) -> u32 {
        self.0
    }

    /// Returns the value as `i32`, safe because construction validated the range.
    #[cfg(unix)]
    pub fn as_i32(self) -> i32 {
        // Construction guarantees self.0 <= i32::MAX, so this never wraps.
        self.0.cast_signed()
    }
}

impl TryFrom<u32> for Pid {
    type Error = PidRangeError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if value == 0 || value > i32::MAX as u32 {
            return Err(PidRangeError(value));
        }
        Ok(Self(value))
    }
}

impl fmt::Display for Pid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A port: its number and its protocol.
///
/// TCP and UDP number their ports apart, thus TCP port 53 and UDP port 53 are two
/// different ports, and one process can have both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Port {
    /// The number of the port.
    pub number: u16,
    /// The protocol of the port.
    pub protocol: Protocol,
}

impl fmt::Display for Port {
    /// Writes, for example, `TCP port 8080`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} port {}", self.protocol, self.number)
    }
}

#[cfg(test)]
impl Port {
    /// The TCP port `number`.
    pub fn tcp(number: u16) -> Self {
        Self {
            number,
            protocol: Protocol::TCP,
        }
    }

    /// The UDP port `number`.
    pub fn udp(number: u16) -> Self {
        Self {
            number,
            protocol: Protocol::UDP,
        }
    }
}

/// Formats the message for a list with no row: the empty table of the TUI, and
/// `portcul list`. `ports` are the ports that the person selected.
///
/// For example, `No processes found on ports 3000-3999`.
pub fn format_no_rows(ports: Option<PortRange>) -> String {
    match ports {
        None => "No process listens on a TCP port or has a UDP port".to_string(),
        Some(port) if port.is_one_port() => format!("No processes found on port {port}"),
        Some(ports) => format!("No processes found on ports {ports}"),
    }
}

/// A process that listens on a TCP port, or that has a UDP port.
///
/// A single `ListeningProcess` represents all sockets that a given process
/// has open on a single port. A process can listen on multiple addresses
/// for the same port (e.g., `0.0.0.0` and `::` for dual-stack); those are
/// collected into `addresses` in sorted order. The TCP port and the UDP port of
/// one number are two ports, thus two values.
#[derive(Debug, Clone)]
pub struct ListeningProcess {
    /// Process ID.
    pub pid: Pid,
    /// Process name, with each control character escaped by [`escape_controls`].
    pub name: String,
    /// The port.
    pub port: Port,
    /// Bind addresses for this (pid, port), sorted. Non-empty.
    pub addresses: Vec<String>,
}

/// Groups flat `ListeningProcess` entries by (port, pid, name), merging their
/// addresses into a single entry with a sorted, deduplicated address list.
///
/// Inputs with any number of addresses are accepted; all of them flow into the
/// output group. The result order tracks the first occurrence of each group
/// key in the input.
pub fn group_by_process(flat: Vec<ListeningProcess>) -> Vec<ListeningProcess> {
    use std::collections::HashMap;

    // Key by (port, pid, name). Track insertion order via a parallel Vec so
    // the output is deterministic given a deterministic input order.
    let mut index: HashMap<(Port, Pid, String), usize> = HashMap::new();
    let mut groups: Vec<ListeningProcess> = Vec::new();

    for entry in flat {
        let key = (entry.port, entry.pid, entry.name.clone());
        match index.get(&key).and_then(|&i| groups.get_mut(i)) {
            Some(group) => group.addresses.extend(entry.addresses),
            None => {
                index.insert(key, groups.len());
                groups.push(entry);
            }
        }
    }

    for group in &mut groups {
        group.addresses.sort();
        group.addresses.dedup();
    }

    groups
}

/// Makes a process name safe to print on a terminal.
///
/// A process name comes from outside the program. A control character in it,
/// for example ESC or a newline, would reach the terminal whole, so an escape
/// sequence could change the screen and a newline could fake a second row.
/// Each control character becomes its `escape_default` text (for example
/// `\u{1b}` or `\n`), as `ps` escapes such bytes. Each other character stays.
pub fn escape_controls(name: &str) -> String {
    let mut escaped = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_control() {
            escaped.extend(c.escape_default());
        } else {
            escaped.push(c);
        }
    }
    escaped
}

/// Collects each process that listens on a TCP port or has a UDP port.
///
/// Uses the `listeners` crate, which reads the kernel directly to find the
/// sockets: libproc through FFI on macOS, and `/proc` on Linux. It starts no
/// external program.
///
/// The crate returns each TCP socket and each UDP socket, and [`has_row`] tells
/// which of them the list keeps. The list also holds the UDP ports of clients,
/// thus `portcul kill` takes its targets from [`kill_candidates`].
///
/// # Errors
///
/// Returns an error if the underlying system call to enumerate listeners fails.
pub fn collect_listeners() -> anyhow::Result<Vec<ListeningProcess>> {
    let sockets =
        listeners::get_all().map_err(|e| anyhow::anyhow!("failed to enumerate listeners: {e}"))?;
    rows_of_sockets(&sockets).map_err(|e| anyhow::anyhow!("{e}"))
}

/// Tells whether a row of the list shows `socket`.
///
/// TCP has a state for a socket that listens, and only such a socket has a row. A
/// client that is connected from a port does not listen on it.
///
/// UDP has no such state, so a server and a client look the same, and each of the
/// two has a row. Port 0 is not a port: the socket is bound to none.
fn has_row(socket: &Listener) -> bool {
    match socket.protocol {
        Protocol::TCP => socket.state == SocketState::Listen,
        Protocol::UDP => socket.socket.port() != 0,
    }
}

/// Gives one row for each process and port of `sockets`, sorted by the number of
/// the port and then by the PID. If a process has the TCP port and the UDP port of
/// one number, the TCP port comes first.
///
/// # Errors
///
/// Returns an error when the PID of a socket is out of the range of [`Pid`].
fn rows_of_sockets<'a>(
    sockets: impl IntoIterator<Item = &'a Listener>,
) -> Result<Vec<ListeningProcess>, PidRangeError> {
    let flat = sockets
        .into_iter()
        .filter(|socket| has_row(socket))
        .map(|socket| {
            Ok(ListeningProcess {
                pid: Pid::try_from(socket.process.pid)?,
                name: escape_controls(&socket.process.name),
                port: Port {
                    number: socket.socket.port(),
                    protocol: socket.protocol,
                },
                addresses: vec![socket.socket.ip().to_string()],
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let mut rows = group_by_process(flat);
    rows.sort_by_key(|row| (row.port.number, row.pid, row.port.protocol == Protocol::UDP));
    Ok(rows)
}

/// A signal that `portcul` sends to stop a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillSignal {
    /// SIGTERM, which asks the process to stop. The process can clean up
    /// first, and it can ignore the signal.
    Term,
    /// SIGKILL, which stops the process at once. The process cannot ignore the
    /// signal, and it cannot clean up.
    Kill,
}

impl KillSignal {
    /// Returns the number of the signal.
    #[cfg(unix)]
    fn as_raw(self) -> libc::c_int {
        match self {
            Self::Term => libc::SIGTERM,
            Self::Kill => libc::SIGKILL,
        }
    }
}

impl fmt::Display for KillSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Term => "SIGTERM",
            Self::Kill => "SIGKILL",
        })
    }
}

/// Sends `signal` to the process `pid`.
///
/// # Errors
///
/// Returns the error of the kill syscall, with its errno (for example EPERM,
/// when the process belongs to a different user). ESRCH gets its own message,
/// because it means that the process exited after the list was read.
pub fn kill_process(pid: Pid, signal: KillSignal) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        // SAFETY: libc::kill is a standard POSIX call. KillSignal::as_raw() gives
        // only the valid signal numbers SIGTERM and SIGKILL. Pid::as_i32() is safe
        // because the Pid type validates at construction that the value is in
        // 1..=i32::MAX, preventing kill(0, sig) and kill(-1, sig).
        let ret = unsafe { libc::kill(pid.as_i32(), signal.as_raw()) };
        if ret != 0 {
            return Err(kill_error(&std::io::Error::last_os_error()));
        }
        Ok(())
    }

    #[cfg(not(unix))]
    {
        Err(anyhow::anyhow!(
            "cannot send {signal} to PID {pid}: killing processes is not supported on this platform"
        ))
    }
}

/// Tells whether a process still has a port, by the list that was read last.
///
/// The OS can give the PID of a process that exited to a different process, so
/// a row with the same PID but a different name or port is a different
/// process, and a kill must not go to it.
#[must_use]
pub fn still_listening(fresh: &[ListeningProcess], pid: Pid, name: &str, port: Port) -> bool {
    fresh
        .iter()
        .any(|l| l.pid == pid && l.port == port && l.name == name)
}

/// Formats the message for a process that no longer listens on its TCP port, or
/// that no longer has its UDP port.
///
/// For example, `server (PID 100) no longer listens on TCP port 8080. Nothing was
/// sent.` and `server (PID 100) no longer has UDP port 53. Nothing was sent.`
#[must_use]
pub fn format_not_listening(name: &str, pid: Pid, port: Port) -> String {
    let lost = match port.protocol {
        Protocol::TCP => "listens on",
        Protocol::UDP => "has",
    };
    format!("{name} (PID {pid}) no longer {lost} {port}. Nothing was sent.")
}

/// Sends SIGTERM to each target through `kill`, and prints one line for each
/// result.
///
/// `fresh` is the list of listeners that the caller read just before the kill.
/// A target gets `kill` only when `fresh` still has a row with the same PID,
/// name, and port (see [`still_listening`]). Else the process exited, and the
/// OS can give its PID to a different process, so the function prints one line
/// to standard error and sends nothing.
///
/// A success prints to standard output, and a failure prints to standard
/// error. The function tries each target, also after a failure.
///
/// # Errors
///
/// Returns an error that counts the failed kills when one kill or more failed.
/// A target that no longer listens counts as a failed kill.
pub fn kill_targets(
    targets: &[&ListeningProcess],
    fresh: &[ListeningProcess],
    kill: impl Fn(Pid) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut failed = 0_usize;
    for listener in targets {
        if !still_listening(fresh, listener.pid, &listener.name, listener.port) {
            eprintln!(
                "{}",
                format_not_listening(&listener.name, listener.pid, listener.port)
            );
            failed += 1;
            continue;
        }
        match kill(listener.pid) {
            Ok(()) => println!("{}", format_kill_result(listener)),
            Err(e) => {
                eprintln!("Failed to kill PID {}: {e}", listener.pid);
                failed += 1;
            }
        }
    }
    let total = targets.len();
    anyhow::ensure!(
        failed == 0,
        "{failed} of {total} {} failed",
        if total == 1 { "kill" } else { "kills" }
    );
    Ok(())
}

/// Sends SIGTERM to the targets after the user answered the prompt.
///
/// If `answer` is not `y` (any case, spaces around it ignored), the function
/// prints `Cancelled.` to standard error and returns `Ok(())` without a read.
/// Else it calls `read_listeners` to read the list again, because the user can
/// leave the prompt open for any time, and then it calls [`kill_targets`] with
/// that list. A target that the new list no longer holds with the same PID,
/// name, and port gets no signal.
///
/// # Errors
///
/// Returns an error when `read_listeners` fails (no signal was sent), or when
/// a kill failed or a target no longer listens.
pub fn kill_after_confirmation(
    targets: &[&ListeningProcess],
    answer: &str,
    read_listeners: impl FnOnce() -> anyhow::Result<Vec<ListeningProcess>>,
    kill: impl Fn(Pid) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if !answer.trim().eq_ignore_ascii_case("y") {
        eprintln!("Cancelled.");
        return Ok(());
    }
    let fresh =
        read_listeners().context("cannot read the listeners again, so no signal was sent")?;
    kill_targets(targets, &fresh, kill)
}

/// Turns the OS error of a failed kill(2) into the error of [`kill_process`].
///
/// The text of `error` stays in the message, so the errno is not lost. ESRCH
/// gets its own message, because it means that the process exited after the
/// list was read.
#[cfg(unix)]
fn kill_error(error: &std::io::Error) -> anyhow::Error {
    if error.raw_os_error() == Some(libc::ESRCH) {
        anyhow::anyhow!("the process exited before the signal reached it ({error})")
    } else {
        anyhow::anyhow!("{error}")
    }
}

/// Formats the header shown before listing processes to kill.
///
/// `targets` are the processes that listen on the TCP port `port`. The header
/// counts the processes, because each one gets one SIGTERM. The CLI prints one
/// line for each address, so the header also counts the addresses when that count
/// is different.
///
/// Examples: "Found 2 processes on TCP port 8080:" and
/// "Found 1 process (2 addresses) on TCP port 8080:"
pub fn format_kill_header(targets: &[&ListeningProcess], port: u16) -> String {
    let processes = targets.len();
    let addresses: usize = targets.iter().map(|l| l.addresses.len()).sum();
    let found = counted(processes, "process", "processes");
    if addresses == processes {
        format!("Found {found} on TCP port {port}:")
    } else {
        let addresses = counted(addresses, "address", "addresses");
        format!("Found {found} ({addresses}) on TCP port {port}:")
    }
}

/// Formats the question that `portcul kill` asks before it sends SIGTERM.
///
/// `targets` are the processes that the header of [`format_kill_header`]
/// counts. The question asks about "this process" for one process.
pub fn format_kill_prompt(targets: &[&ListeningProcess]) -> &'static str {
    if targets.len() == 1 {
        "Kill this process? [y/n] "
    } else {
        "Kill these processes? [y/n] "
    }
}

/// Formats `count` with the singular noun for one item and the plural noun
/// for each other count, for example "1 process" or "2 processes".
fn counted(count: usize, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{count} {noun}")
}

/// Formats the result message after sending SIGTERM.
///
/// Example: "Sent SIGTERM to nginx (PID 1234)"
pub fn format_kill_result(listener: &ListeningProcess) -> String {
    format!("Sent SIGTERM to {} (PID {})", listener.name, listener.pid)
}

/// Formats a single (process, address) pair as a line of the preview of
/// `portcul kill`. The list has a table of its own, [`format_table`].
///
/// Output format: `  PID <pid>  <name>   <protocol> <address>:<port>`
///
/// The name is padded to [`NAME_COLUMN_WIDTH`] display columns, so a wide
/// name (CJK, emoji) does not move the address column.
pub fn format_process_line(listener: &ListeningProcess, address: &str) -> String {
    format!(
        "  PID {:<7} {} {} {}:{}",
        listener.pid,
        textfit::pad_right(&listener.name, NAME_COLUMN_WIDTH),
        listener.port.protocol,
        address,
        listener.port.number
    )
}

/// The display width of the name column of [`format_process_line`].
const NAME_COLUMN_WIDTH: usize = 20;

/// The name of each column of the interactive table and of [`format_table`], in
/// order.
pub const COLUMN_NAMES: [&str; 5] = ["Port", "Proto", "PID", "Process", "Address"];

/// The spaces between two columns of [`format_table`].
const COLUMN_GAP: &str = "  ";

/// Formats the table that `portcul list` prints: the header, and one line for each
/// process, port, and address of `listeners`.
///
/// Each column is as wide as its widest value, in display columns, and the
/// function cuts no value. A pipe has no width, and `grep` must find the whole
/// name. No line ends with a space.
pub fn format_table(listeners: &[ListeningProcess]) -> String {
    let rows = listeners.iter().flat_map(|listener| {
        listener.addresses.iter().map(|address| {
            [
                listener.port.number.to_string(),
                listener.port.protocol.to_string(),
                listener.pid.to_string(),
                listener.name.clone(),
                address.clone(),
            ]
        })
    });
    let lines: Vec<[String; COLUMN_NAMES.len()]> = std::iter::once(COLUMN_NAMES.map(String::from))
        .chain(rows)
        .collect();

    let mut widths = [0; COLUMN_NAMES.len()];
    for line in &lines {
        for (width, value) in widths.iter_mut().zip(line) {
            *width = value.width().max(*width);
        }
    }

    let mut table = String::new();
    for [padded @ .., last] in &lines {
        for (value, width) in padded.iter().zip(widths) {
            table.push_str(&textfit::pad_right(value, width));
            table.push_str(COLUMN_GAP);
        }
        table.push_str(last);
        table.push('\n');
    }
    table
}

/// Keeps only the listeners on `ports`, TCP and UDP. With no `ports`, it keeps each
/// listener.
pub fn keep_ports(
    mut listeners: Vec<ListeningProcess>,
    ports: Option<PortRange>,
) -> Vec<ListeningProcess> {
    if let Some(ports) = ports {
        listeners.retain(|listener| ports.contains(listener.port.number));
    }
    listeners
}

/// Gives the processes that `portcul kill <port>` stops: each one that listens
/// on the TCP port.
///
/// A process that has only the UDP port of the same number is not in the result.
/// The list also holds the UDP ports of clients, and a kill by number must not
/// stop a client.
pub fn kill_candidates(listeners: &[ListeningProcess], port: u16) -> Vec<&ListeningProcess> {
    let port = Port {
        number: port,
        protocol: Protocol::TCP,
    };
    listeners.iter().filter(|l| l.port == port).collect()
}

/// Formats the message for `portcul kill <port>` when [`kill_candidates`] gives no
/// process.
///
/// `listeners` is the list that `portcul list` shows. If it holds the UDP port of
/// that number, the message says why `kill` stops nothing, and what to do.
pub fn format_no_candidate(listeners: &[ListeningProcess], port: u16) -> String {
    if !listeners.iter().any(|l| l.port.number == port) {
        format!("No processes found on port {port}")
    } else {
        format!(
            "No process listens on TCP port {port}. A process has UDP port {port}, but \
             `portcul kill` stops only a process that listens on a TCP port. To stop the process \
             with the UDP port, run `portcul`, select its row, and press `d`."
        )
    }
}

/// Tells whether the name or the port of `listener` contains `text`.
///
/// The case of the letters makes no difference. The port matches as decimal
/// text, so `80` matches port 80 and port 8080. An empty text matches each
/// listener.
#[must_use]
pub fn matches_filter(listener: &ListeningProcess, text: &str) -> bool {
    let text = text.to_lowercase();
    listener.name.to_lowercase().contains(&text) || listener.port.number.to_string().contains(&text)
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// Each test that reads the sockets of this process, or that starts a
    /// child process, holds this lock.
    ///
    /// Between `fork` and `exec`, a child holds a copy of each open socket. On
    /// Linux, the `listeners` crate gives a socket to only one of the processes
    /// that hold it. Thus, without the lock, a listener of this process can go
    /// to the child in the list.
    static SOCKETS_AND_CHILDREN: Mutex<()> = Mutex::new(());

    /// Takes the lock, also after a test that panicked with it.
    fn lock_sockets_and_children() -> MutexGuard<'static, ()> {
        SOCKETS_AND_CHILDREN
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn test_collect_listeners_returns_sorted() {
        // This is an integration test - it calls the real system
        // We can't assert specific processes, but we can verify the sort order
        if let Ok(listeners) = collect_listeners() {
            for window in listeners.windows(2) {
                assert!(
                    (window[0].port.number, window[0].pid)
                        <= (window[1].port.number, window[1].pid),
                    "listeners should be sorted by (port, pid)"
                );
            }
        }
    }

    /// The raw socket of the process `pid` on `address`, for example
    /// `127.0.0.1:80`.
    fn socket(pid: u32, address: &str, protocol: Protocol, state: SocketState) -> Listener {
        Listener {
            process: listeners::Process {
                pid,
                name: "server".to_string(),
                path: String::new(),
            },
            socket: address.parse().expect("a socket address"),
            protocol,
            state,
        }
    }

    /// The PID and the port of each row that `sockets` gives.
    fn rows(sockets: &[Listener]) -> Vec<(u32, Port)> {
        rows_of_sockets(sockets)
            .expect("each PID is in range")
            .iter()
            .map(|row| (row.pid.as_u32(), row.port))
            .collect()
    }

    /// A TCP client has a port too, but it does not listen on it.
    #[test]
    fn test_a_tcp_socket_has_a_row_only_while_it_listens() {
        for state in [
            SocketState::Established,
            SocketState::SynSent,
            SocketState::SynReceived,
            SocketState::FinWait1,
            SocketState::FinWait2,
            SocketState::TimeWait,
            SocketState::Closed,
            SocketState::CloseWait,
            SocketState::LastAck,
            SocketState::Closing,
            SocketState::Unknown,
        ] {
            let client = socket(1, "127.0.0.1:80", Protocol::TCP, state);
            assert_eq!(rows(&[client]), [], "{state}");
        }
        let server = socket(1, "127.0.0.1:80", Protocol::TCP, SocketState::Listen);
        assert_eq!(rows(&[server]), [(1, Port::tcp(80))]);
    }

    /// UDP has no state that tells a server from a client, thus each UDP socket
    /// has a row. Port 0 is the port of a socket that is bound to no port.
    #[test]
    fn test_a_udp_socket_has_a_row_for_each_port_but_0() {
        let udp = |address| socket(1, address, Protocol::UDP, SocketState::Unknown);
        for (address, port) in [
            ("0.0.0.0:1", 1),
            ("127.0.0.53:53", 53),
            ("[::]:5353", 5353),
            ("192.0.2.7:65535", 65535),
        ] {
            assert_eq!(rows(&[udp(address)]), [(1, Port::udp(port))], "{address}");
        }
        assert_eq!(rows(&[udp("0.0.0.0:0"), udp("[::]:0")]), []);
    }

    /// The sockets arrive in a random order, and a row that moves at each refresh
    /// is hard to select.
    #[test]
    fn test_the_two_protocols_of_one_port_are_two_rows_in_a_fixed_order() {
        let mut sockets = [
            socket(7, "0.0.0.0:53", Protocol::TCP, SocketState::Listen),
            socket(7, "0.0.0.0:53", Protocol::UDP, SocketState::Unknown),
            socket(8, "0.0.0.0:53", Protocol::UDP, SocketState::Unknown),
        ];
        let expected = [(7, Port::tcp(53)), (7, Port::udp(53)), (8, Port::udp(53))];
        assert_eq!(rows(&sockets), expected);
        sockets.reverse();
        assert_eq!(rows(&sockets), expected);
    }

    /// The sockets of a real process, as the system reports them. A TCP client and
    /// the accepted side of a TCP connection do not listen. A UDP client has a row,
    /// as a UDP server has.
    #[test]
    fn collect_listeners_holds_the_tcp_listeners_and_the_udp_sockets() {
        use std::net::{TcpListener, TcpStream, UdpSocket};

        /// Sorts `ports` as the list does. A UDP port can have the number of a
        /// TCP port.
        fn sorted<const N: usize>(mut ports: [Port; N]) -> [Port; N] {
            ports.sort_by_key(|port| (port.number, port.protocol == Protocol::UDP));
            ports
        }

        let _lock = lock_sockets_and_children();
        let own_ports = || -> Vec<Port> {
            collect_listeners()
                .expect("the list of the listeners can be read")
                .iter()
                .filter(|listener| listener.pid.as_u32() == std::process::id())
                .map(|listener| listener.port)
                .collect()
        };

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a TCP port");
        let address = listener.local_addr().expect("the listener has an address");
        let client = TcpStream::connect(address).expect("connect to the listener");
        let (server, _) = listener.accept().expect("accept the connection");

        let udp_server = UdpSocket::bind("127.0.0.1:0").expect("bind a UDP port");
        let udp_address = udp_server.local_addr().expect("the server has an address");
        let udp_client = UdpSocket::bind("127.0.0.1:0").expect("bind a second UDP port");
        udp_client.connect(udp_address).expect("connect a UDP port");
        let client_address = udp_client.local_addr().expect("the client has an address");

        let tcp = Port::tcp(address.port());
        let udp = [udp_address, client_address].map(|address| Port::udp(address.port()));
        assert_eq!(own_ports(), sorted([tcp, udp[0], udp[1]]));

        // No other test of this crate opens a socket, so this process has only
        // the two UDP ports after the listener is closed.
        drop(listener);
        assert_eq!(own_ports(), sorted(udp), "no open TCP socket listens");
        drop((client, server, udp_server, udp_client));
    }

    /// A PID that no process can have, so a real kill(2) of it gives ESRCH.
    ///
    /// It is above the PID limit of each kernel: 99999 on macOS, and
    /// `PID_MAX_LIMIT` (4194304) on 64-bit Linux. A lower value, for example
    /// 4,000,000, is a valid Linux PID, and the test would send SIGTERM to the
    /// process that has it. `Pid` accepts this value, and PID 0 is not one
    /// process (kill(0, sig) signals the whole process group).
    const NO_SUCH_PID: u32 = i32::MAX.cast_unsigned();

    #[test]
    fn test_kill_nonexistent_process() {
        let result = kill_process(Pid::try_from(NO_SUCH_PID).unwrap(), KillSignal::Term);
        assert!(result.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn test_kill_of_an_exited_process_says_that_it_exited() {
        // No process has this PID, so kill(2) gives ESRCH: the process
        // exited after the list was read.
        let error =
            kill_process(Pid::try_from(NO_SUCH_PID).unwrap(), KillSignal::Term).unwrap_err();
        let text = error.to_string();
        assert!(
            text.contains("exited"),
            "ESRCH needs its own message: {text}"
        );
        assert!(
            text.contains("os error"),
            "the message must keep the errno: {text}"
        );
    }

    /// Starts a child that ignores the signals of `ignored`, sends it each
    /// signal of `signals`, and returns the signal that stopped it.
    ///
    /// The child is `cat`, which ends when its standard input closes. Thus a
    /// child that no signal stopped ends by itself with `None`, and the test
    /// needs no time limit.
    #[cfg(unix)]
    fn signal_that_stops_a_child(ignored: &[i32], signals: &[KillSignal]) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        use std::process::Stdio;

        let _lock = lock_sockets_and_children();
        let mut command = childenv::fixture_command("cat");
        command.stdin(Stdio::piped()).stdout(Stdio::null());
        stopsignals::testing::start_with_dispositions(&mut command, ignored);
        let mut child = command.spawn().expect("start cat");
        let pid = Pid::try_from(child.id()).expect("the PID of a child is in range");
        for &signal in signals {
            kill_process(pid, signal).expect("send the signal to the child");
        }
        // `wait` closes the standard input of the child first.
        child.wait().expect("wait for the child").signal()
    }

    #[cfg(unix)]
    #[test]
    fn test_sigkill_stops_a_process_that_ignores_sigterm() {
        let stopped_by =
            signal_that_stops_a_child(&[libc::SIGTERM], &[KillSignal::Term, KillSignal::Kill]);
        assert_eq!(stopped_by, Some(libc::SIGKILL));
    }

    #[cfg(unix)]
    #[test]
    fn test_sigterm_stops_a_process_that_does_not_ignore_it() {
        let stopped_by = signal_that_stops_a_child(&[], &[KillSignal::Term]);
        assert_eq!(stopped_by, Some(libc::SIGTERM));
    }

    fn kill_target(pid: u32) -> ListeningProcess {
        ListeningProcess {
            pid: Pid::try_from(pid).unwrap(),
            name: "server".to_string(),
            port: Port::tcp(8080),
            addresses: vec!["0.0.0.0".to_string()],
        }
    }

    #[test]
    fn test_kill_targets_fails_when_every_kill_fails() {
        let a = kill_target(100);
        let b = kill_target(200);
        let result = kill_targets(&[&a, &b], &[a.clone(), b.clone()], |_| {
            Err(anyhow::anyhow!("EPERM"))
        });
        let error = result.expect_err("a failed kill must give an error");
        assert!(error.to_string().contains("2 of 2"), "{error}");
    }

    #[test]
    fn test_kill_targets_fails_when_one_kill_fails() {
        let a = kill_target(100);
        let b = kill_target(200);
        let bad = Pid::try_from(200_u32).unwrap();
        let tried = std::cell::RefCell::new(Vec::new());
        let result = kill_targets(&[&a, &b], &[a.clone(), b.clone()], |pid| {
            tried.borrow_mut().push(pid);
            if pid == bad {
                Err(anyhow::anyhow!("EPERM"))
            } else {
                Ok(())
            }
        });
        let error = result.expect_err("a failed kill must give an error");
        assert!(error.to_string().contains("1 of 2"), "{error}");
        assert_eq!(tried.borrow().len(), 2, "each target gets a kill");
    }

    #[test]
    fn test_kill_targets_succeeds_when_every_kill_succeeds() {
        let a = kill_target(100);
        assert!(kill_targets(&[&a], std::slice::from_ref(&a), |_| Ok(())).is_ok());
    }

    #[test]
    fn test_kill_targets_sends_nothing_to_a_target_that_no_longer_listens() {
        let a = kill_target(100);
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_targets(&[&a], &[kill_target(200)], |pid| {
            calls.borrow_mut().push(pid);
            Ok(())
        });
        assert!(calls.borrow().is_empty(), "no signal may go out");
        let error = result.expect_err("a target that left must give an error");
        assert!(error.to_string().contains("1 of 1"), "{error}");
    }

    #[test]
    fn test_kill_targets_sends_nothing_when_the_pid_has_a_new_owner() {
        let a = kill_target(100);
        let mut reused = kill_target(100);
        reused.name = "other-program".to_string();
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_targets(&[&a], &[reused], |pid| {
            calls.borrow_mut().push(pid);
            Ok(())
        });
        assert!(calls.borrow().is_empty(), "no signal may go out");
        assert!(result.is_err());
    }

    #[test]
    fn test_kill_targets_sends_nothing_when_the_pid_listens_on_a_different_port() {
        let a = kill_target(100);
        let moved = ListeningProcess {
            port: Port::tcp(9090),
            ..kill_target(100)
        };
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_targets(&[&a], &[moved], |pid| {
            calls.borrow_mut().push(pid);
            Ok(())
        });
        assert!(calls.borrow().is_empty(), "no signal may go out");
        let error = result.expect_err("a target on a different port must give an error");
        assert!(error.to_string().contains("1 of 1"), "{error}");
    }

    /// A process that closed its TCP port and kept the UDP port of the same
    /// number does not listen on the port of the target.
    #[test]
    fn test_kill_targets_sends_nothing_when_only_the_udp_port_stays() {
        let a = kill_target(100);
        let only_udp = ListeningProcess {
            port: Port::udp(8080),
            ..kill_target(100)
        };
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_targets(&[&a], &[only_udp], |pid| {
            calls.borrow_mut().push(pid);
            Ok(())
        });
        assert!(calls.borrow().is_empty(), "no signal may go out");
        let error = result.expect_err("a target that left must give an error");
        assert!(error.to_string().contains("1 of 1"), "{error}");
    }

    #[test]
    fn test_kill_candidates_holds_no_process_of_a_udp_port() {
        let on = |pid, port| ListeningProcess {
            port,
            ..kill_target(pid)
        };
        let listeners = [
            on(1, Port::udp(53)),
            on(2, Port::tcp(53)),
            on(2, Port::udp(53)),
            on(3, Port::tcp(80)),
            on(4, Port::udp(123)),
        ];
        let candidates = |port| -> Vec<(u32, Port)> {
            kill_candidates(&listeners, port)
                .iter()
                .map(|l| (l.pid.as_u32(), l.port))
                .collect()
        };
        assert_eq!(candidates(53), [(2, Port::tcp(53))]);
        assert_eq!(candidates(123), []);
    }

    #[test]
    fn test_kill_targets_sends_only_to_the_targets_that_still_listen() {
        let a = kill_target(100);
        let b = kill_target(200);
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_targets(&[&a, &b], &[kill_target(200)], |pid| {
            calls.borrow_mut().push(pid);
            Ok(())
        });
        assert_eq!(*calls.borrow(), vec![Pid::try_from(200_u32).unwrap()]);
        let error = result.expect_err("a target that left must give an error");
        assert!(error.to_string().contains("1 of 2"), "{error}");
    }

    #[test]
    fn test_kill_after_confirmation_reads_the_list_again_after_yes() {
        let a = kill_target(100);
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_after_confirmation(
            &[&a],
            "y\n",
            || Ok(vec![]),
            |pid| {
                calls.borrow_mut().push(pid);
                Ok(())
            },
        );
        assert!(calls.borrow().is_empty(), "no signal may go out");
        assert!(result.is_err());
    }

    #[test]
    fn test_kill_after_confirmation_sends_nothing_when_the_new_read_fails() {
        let a = kill_target(100);
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_after_confirmation(
            &[&a],
            "y\n",
            || Err(anyhow::anyhow!("boom")),
            |pid| {
                calls.borrow_mut().push(pid);
                Ok(())
            },
        );
        assert!(calls.borrow().is_empty(), "no signal may go out");
        let error = result.expect_err("a failed read must give an error");
        assert!(
            format!("{error:#}").contains("no signal was sent"),
            "{error:#}"
        );
    }

    #[test]
    fn test_kill_after_confirmation_kills_a_target_that_still_listens() {
        let a = kill_target(100);
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_after_confirmation(
            &[&a],
            "Y\n",
            || Ok(vec![kill_target(100)]),
            |pid| {
                calls.borrow_mut().push(pid);
                Ok(())
            },
        );
        assert_eq!(*calls.borrow(), vec![Pid::try_from(100_u32).unwrap()]);
        assert!(result.is_ok());
    }

    #[test]
    fn test_kill_after_confirmation_cancels_without_reading_the_list() {
        let a = kill_target(100);
        let read = std::cell::Cell::new(false);
        let calls = std::cell::RefCell::new(Vec::new());
        let result = kill_after_confirmation(
            &[&a],
            "n\n",
            || {
                read.set(true);
                Ok(vec![])
            },
            |pid| {
                calls.borrow_mut().push(pid);
                Ok(())
            },
        );
        assert!(!read.get(), "a cancel must not read the list");
        assert!(calls.borrow().is_empty());
        assert!(result.is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn test_kill_error_keeps_the_errno_of_eperm() {
        let text = kill_error(&std::io::Error::from_raw_os_error(libc::EPERM)).to_string();
        let expected = std::io::Error::from_raw_os_error(libc::EPERM).to_string();
        assert_eq!(text, expected);
        assert!(!text.contains("exited"), "only ESRCH says exited: {text}");
    }

    #[test]
    fn test_pid_display() {
        assert_eq!(Pid::try_from(1234_u32).unwrap().to_string(), "1234");
    }

    #[test]
    fn test_pid_ordering() {
        let pid1 = Pid::try_from(1_u32).unwrap();
        let pid2 = Pid::try_from(2_u32).unwrap();
        assert!(pid1 < pid2);
        assert_eq!(
            Pid::try_from(42_u32).unwrap(),
            Pid::try_from(42_u32).unwrap()
        );
    }

    #[test]
    fn test_pid_rejects_values_above_i32_max() {
        // u32::MAX would wrap to -1 as i32, causing kill(-1, sig) to signal all processes
        assert!(Pid::try_from(u32::MAX).is_err());
        assert!(Pid::try_from(i32::MAX as u32 + 1).is_err());
    }

    #[test]
    fn test_pid_rejects_zero() {
        // kill(0, sig) signals the whole process group of the caller, which
        // holds portcul itself.
        let error = Pid::try_from(0_u32).expect_err("PID 0 is not one process");
        assert!(error.to_string().contains("process group"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn test_pid_accepts_i32_max() {
        let pid = Pid::try_from(i32::MAX as u32).unwrap();
        assert_eq!(pid.as_i32(), i32::MAX);
        assert_eq!(pid.as_u32(), i32::MAX as u32);
    }

    #[cfg(unix)]
    #[test]
    fn test_pid_as_i32_matches_as_u32() {
        let pid = Pid::try_from(1234_u32).unwrap();
        assert_eq!(pid.as_i32(), 1234);
        assert_eq!(pid.as_u32(), 1234);
    }

    /// Builds a listener on `port` for the tests of the texts of the CLI.
    fn port_listener(pid: u32, name: &str, port: Port, addresses: &[&str]) -> ListeningProcess {
        ListeningProcess {
            pid: Pid::try_from(pid).unwrap(),
            name: name.to_string(),
            port,
            addresses: addresses.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn test_format_kill_header_single() {
        let nginx = port_listener(1234, "nginx", Port::tcp(8080), &["0.0.0.0"]);
        let header = format_kill_header(&[&nginx], 8080);
        assert_eq!(header, "Found 1 process on TCP port 8080:");
    }

    #[test]
    fn test_format_kill_header_multiple() {
        let a = port_listener(100, "nginx", Port::tcp(443), &["0.0.0.0"]);
        let b = port_listener(200, "nginx", Port::tcp(443), &["127.0.0.1"]);
        let c = port_listener(300, "caddy", Port::tcp(443), &["::"]);
        let header = format_kill_header(&[&a, &b, &c], 443);
        assert_eq!(header, "Found 3 processes on TCP port 443:");
    }

    #[test]
    fn test_format_kill_header_one_dual_stack_process_counts_one_process() {
        // One process that listens on 0.0.0.0 and on :: prints two address
        // lines, but it is one process, and it gets one SIGTERM.
        let node = port_listener(4321, "node", Port::tcp(8080), &["0.0.0.0", "::"]);
        let header = format_kill_header(&[&node], 8080);
        assert_eq!(header, "Found 1 process (2 addresses) on TCP port 8080:");
    }

    #[test]
    fn test_format_kill_header_counts_addresses_when_they_differ_from_processes() {
        let a = port_listener(100, "nginx", Port::tcp(80), &["0.0.0.0", "::"]);
        let b = port_listener(200, "nginx", Port::tcp(80), &["127.0.0.1"]);
        let header = format_kill_header(&[&a, &b], 80);
        assert_eq!(header, "Found 2 processes (3 addresses) on TCP port 80:");
    }

    #[test]
    fn test_format_kill_prompt_one_dual_stack_process_asks_about_this_process() {
        let node = port_listener(4321, "node", Port::tcp(8080), &["0.0.0.0", "::"]);
        assert_eq!(format_kill_prompt(&[&node]), "Kill this process? [y/n] ");
    }

    #[test]
    fn test_format_kill_prompt_two_processes_asks_about_these_processes() {
        let a = port_listener(100, "nginx", Port::tcp(80), &["0.0.0.0"]);
        let b = port_listener(200, "nginx", Port::tcp(80), &["127.0.0.1"]);
        assert_eq!(
            format_kill_prompt(&[&a, &b]),
            "Kill these processes? [y/n] "
        );
    }

    #[test]
    fn test_format_kill_result() {
        let listener = ListeningProcess {
            pid: Pid::try_from(1234_u32).unwrap(),
            name: "nginx".to_string(),
            port: Port::tcp(8080),
            addresses: vec!["0.0.0.0".to_string()],
        };
        let msg = format_kill_result(&listener);
        assert_eq!(msg, "Sent SIGTERM to nginx (PID 1234)");
    }

    /// The number of each port that [`keep_ports`] keeps for the text `ports`.
    fn kept(ports: Option<&str>) -> Vec<Port> {
        let listeners = [
            Port::tcp(79),
            Port::tcp(80),
            Port::udp(80),
            Port::udp(443),
            Port::tcp(444),
            Port::tcp(8080),
        ]
        .map(|port| port_listener(1, "server", port, &["0.0.0.0"]));
        let ports = ports.map(|text| text.parse().expect("a port or a range"));
        keep_ports(listeners.to_vec(), ports)
            .iter()
            .map(|listener| listener.port)
            .collect()
    }

    #[test]
    fn test_keep_ports_keeps_each_protocol_of_the_ports() {
        assert_eq!(kept(Some("80")), [Port::tcp(80), Port::udp(80)]);
        assert_eq!(
            kept(Some("80-443")),
            [Port::tcp(80), Port::udp(80), Port::udp(443)]
        );
        assert_eq!(kept(Some("81-442")), []);
        assert_eq!(kept(None).len(), 6);
    }

    #[test]
    fn test_format_process_line_shows_the_protocol_before_the_address() {
        let server = |port| port_listener(1234, "nginx", port, &["0.0.0.0"]);
        assert_eq!(
            format_process_line(&server(Port::tcp(8080)), "0.0.0.0"),
            "  PID 1234    nginx                TCP 0.0.0.0:8080"
        );
        assert_eq!(
            format_process_line(&server(Port::udp(53)), "0.0.0.0"),
            "  PID 1234    nginx                UDP 0.0.0.0:53"
        );
    }

    /// The example of issue #180, with the protocol of each port.
    #[test]
    fn test_format_table_gives_a_header_and_one_row_for_each_process() {
        let nginx = port_listener(1234, "nginx", Port::tcp(80), &["0.0.0.0"]);
        let node = port_listener(5678, "node", Port::tcp(3000), &["127.0.0.1"]);
        let dns = port_listener(912, "dns", Port::udp(5353), &["::"]);
        assert_eq!(
            format_table(&[nginx, node, dns]),
            "Port  Proto  PID   Process  Address\n\
             80    TCP    1234  nginx    0.0.0.0\n\
             3000  TCP    5678  node     127.0.0.1\n\
             5353  UDP    912   dns      ::\n"
        );
    }

    /// Each row is complete, thus `grep` on an address also finds the port.
    #[test]
    fn test_format_table_gives_one_complete_row_for_each_address() {
        let node = port_listener(4_194_304, "node", Port::tcp(49152), &["127.0.0.1", "::1"]);
        assert_eq!(
            format_table(&[node]),
            "Port   Proto  PID      Process  Address\n\
             49152  TCP    4194304  node     127.0.0.1\n\
             49152  TCP    4194304  node     ::1\n"
        );
    }

    /// A pipe has no width, thus the table cuts no name. The widest name sets the
    /// column of the address, and it is not the name with the most characters.
    #[test]
    fn test_format_table_aligns_the_address_for_each_name() {
        let names = [
            "a",
            "a process name of more than thirty columns",
            "日本語テスト日本語テスト日本語テスト日本語テスト",
            "🎉",
            "cafe\u{301}",
        ];
        let listeners = names.map(|name| port_listener(1, name, Port::tcp(80), &["0.0.0.0"]));
        let table = format_table(&listeners);

        let (header, rows) = table.split_once('\n').expect("the table has a header");
        let address_column = header
            .find("Address")
            .expect("the header names the address");
        let rows: Vec<&str> = rows.lines().collect();
        assert_eq!(rows.len(), names.len(), "{table}");
        for (row, name) in rows.iter().zip(names) {
            assert!(
                row.contains(name),
                "the name {name:?} is not whole:\n{table}"
            );
            let before = row
                .strip_suffix("0.0.0.0")
                .expect("the address ends the row");
            assert_eq!(
                unicode_width::UnicodeWidthStr::width(before),
                address_column,
                "the address of {name:?} is not below its header:\n{table}"
            );
        }
    }

    #[test]
    fn test_format_not_listening_names_the_protocol() {
        let pid = Pid::try_from(100_u32).unwrap();
        assert_eq!(
            format_not_listening("server", pid, Port::tcp(8080)),
            "server (PID 100) no longer listens on TCP port 8080. Nothing was sent."
        );
        assert_eq!(
            format_not_listening("server", pid, Port::udp(53)),
            "server (PID 100) no longer has UDP port 53. Nothing was sent."
        );
    }

    /// `portcul list` shows the UDP port, so `portcul kill` must say why it does
    /// not stop its process.
    #[test]
    fn test_format_no_candidate_tells_how_to_stop_a_process_with_a_udp_port() {
        let listeners = [
            port_listener(1, "dns", Port::udp(53), &["0.0.0.0"]),
            port_listener(2, "nginx", Port::tcp(80), &["0.0.0.0"]),
        ];
        assert_eq!(
            format_no_candidate(&listeners, 443),
            "No processes found on port 443"
        );
        assert_eq!(
            format_no_candidate(&listeners, 53),
            "No process listens on TCP port 53. A process has UDP port 53, but `portcul kill` \
             stops only a process that listens on a TCP port. To stop the process with the UDP \
             port, run `portcul`, select its row, and press `d`."
        );
    }

    #[test]
    fn test_format_process_line_alignment() {
        let a = ListeningProcess {
            pid: Pid::try_from(1_u32).unwrap(),
            name: "a".to_string(),
            port: Port::tcp(80),
            addresses: vec!["0.0.0.0".to_string()],
        };
        let b = ListeningProcess {
            pid: Pid::try_from(99999_u32).unwrap(),
            name: "long-process-name".to_string(),
            port: Port::tcp(443),
            addresses: vec!["127.0.0.1".to_string()],
        };
        // The protocol and the address start at one column for each length of the
        // PID and of the name.
        let column = |listener, address: &str| {
            let line = format_process_line(listener, address);
            line.find(address).expect("the line holds the address")
        };
        assert_eq!(column(&a, "0.0.0.0"), column(&b, "127.0.0.1"));
    }

    #[test]
    fn test_escape_controls_removes_each_control_character() {
        let escaped = escape_controls("evil\u{1b}[2J\nname\u{7f}");
        assert!(
            !escaped.chars().any(char::is_control),
            "no control character may reach the terminal: {escaped:?}"
        );
        assert_eq!(escaped, "evil\\u{1b}[2J\\nname\\u{7f}");
    }

    #[test]
    fn test_escape_controls_keeps_multibyte_names() {
        for name in ["日本語", "🎉", "café", "cafe\u{301}"] {
            assert_eq!(escape_controls(name), name);
        }
    }

    #[test]
    fn test_format_process_line_pads_names_by_display_width() {
        // The address column must start at the same terminal column for each
        // name, so the padding counts display columns, not characters.
        let column = |name: &str| {
            let listener = ListeningProcess {
                pid: Pid::try_from(1_u32).unwrap(),
                name: name.to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            };
            let line = format_process_line(&listener, "0.0.0.0");
            let (head, _) = line.rsplit_once(" 0.0.0.0:80").unwrap();
            unicode_width::UnicodeWidthStr::width(head)
        };
        let expected = column("nginx");
        for name in ["日本語", "🎉🎊", "café", "cafe\u{301}"] {
            assert_eq!(column(name), expected, "the column after {name:?} moved");
        }
    }

    #[test]
    fn test_group_by_process_merges_addresses() {
        let flat = vec![
            ListeningProcess {
                pid: Pid::try_from(1221_u32).unwrap(),
                name: "ControlCenter".to_string(),
                port: Port::tcp(5000),
                addresses: vec!["::".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(1221_u32).unwrap(),
                name: "ControlCenter".to_string(),
                port: Port::tcp(5000),
                addresses: vec!["0.0.0.0".to_string()],
            },
        ];
        let grouped = group_by_process(flat);
        assert_eq!(grouped.len(), 1);
        assert_eq!(grouped[0].pid, Pid::try_from(1221_u32).unwrap());
        assert_eq!(grouped[0].port, Port::tcp(5000));
        // Addresses should be sorted for stable ordering
        assert_eq!(grouped[0].addresses, vec!["0.0.0.0", "::"]);
    }

    #[test]
    fn test_group_by_process_keeps_distinct_processes_separate() {
        let flat = vec![
            ListeningProcess {
                pid: Pid::try_from(100_u32).unwrap(),
                name: "a".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(200_u32).unwrap(),
                name: "b".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
        ];
        let grouped = group_by_process(flat);
        // Different PIDs on same port must remain separate
        assert_eq!(grouped.len(), 2);
    }

    #[test]
    fn test_group_by_process_different_ports_stay_separate() {
        let flat = vec![
            ListeningProcess {
                pid: Pid::try_from(100_u32).unwrap(),
                name: "a".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(100_u32).unwrap(),
                name: "a".to_string(),
                port: Port::tcp(443),
                addresses: vec!["0.0.0.0".to_string()],
            },
        ];
        let grouped = group_by_process(flat);
        // Same PID, different ports must remain separate
        assert_eq!(grouped.len(), 2);
    }

    #[test]
    fn test_group_by_process_deduplicates_addresses() {
        let flat = vec![
            ListeningProcess {
                pid: Pid::try_from(1_u32).unwrap(),
                name: "x".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(1_u32).unwrap(),
                name: "x".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
        ];
        let grouped = group_by_process(flat);
        assert_eq!(grouped.len(), 1);
        // Duplicate address entries should not produce duplicate addresses
        assert_eq!(grouped[0].addresses, vec!["0.0.0.0"]);
    }
}
