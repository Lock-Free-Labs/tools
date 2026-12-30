//! portcul - A pretty TUI for viewing and killing processes that listen on TCP
//! ports or have UDP ports.
//!
//! Displays an interactive table of all processes that listen on a TCP port or
//! have a UDP port, with the protocol of each port.
//! Navigate with arrow keys, kill with 'd' or Enter, force kill (SIGKILL) with
//! 'D', refresh with 'r'. Filter the rows by process name or port with '/'.
//!
//! `portcul 8080` and `portcul 3000-3999` show only the processes on these ports.
//!
//! If standard output is not a terminal, prints the same processes as a plain
//! table and exits, as `portcul list` does.

use std::ffi::OsStr;
use std::io::{self, IsTerminal, Write};
use std::ops::ControlFlow;
use std::time::Duration;

use anyhow::{Context, Result};
use buildinfo::version_string;
use clap::{error::ErrorKind, CommandFactory, Parser, Subcommand};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{backend::CrosstermBackend, Terminal};

mod port_range;
mod process;
mod ui;

use port_range::{PortRange, PortRangeError};
use process::{
    collect_listeners, format_kill_header, format_kill_prompt, format_no_candidate, format_no_rows,
    format_process_line, format_table, keep_ports, kill_after_confirmation, kill_candidates,
    kill_process, kill_targets, KillSignal, ListeningProcess, Pid,
};
use ui::{AppState, KillConfirm};

/// The two forms of the command line. The usage that clap makes shows the ports and
/// a subcommand in one line, and [`Cli::refuse_ports_before_a_subcommand`] refuses
/// the two together.
const USAGE: &str = "portcul [OPTIONS] [PORTS]
       portcul [OPTIONS] <COMMAND>";

/// A pretty TUI for viewing and killing processes that listen on TCP ports or
/// have UDP ports.
///
/// Run with no subcommand to launch the interactive TUI. If standard output is
/// not a terminal, for example in `portcul | grep node`, it prints the table of
/// `portcul list` instead.
/// Use subcommands for non-interactive CLI operations.
#[derive(Parser)]
#[command(name = "portcul", version = version_string!(), override_usage = USAGE)]
struct Cli {
    /// Only show processes on this port, for example 8080, or on the ports of this
    /// range, for example 3000-3999, TCP and UDP
    ports: Option<PortRange>,

    #[command(subcommand)]
    command: Option<Command>,

    /// Refresh interval in seconds, 0.1 or more (TUI mode only)
    #[arg(
        short,
        long,
        default_value = "2.0",
        global = true,
        value_parser = |text: &str| durations::parse_seconds(text, MIN_REFRESH),
    )]
    refresh: Duration,
}

impl Cli {
    /// Reads a command line. The first item of `arguments` is the name of the
    /// program.
    ///
    /// This is the one entrance for a command line, thus the tests read the same
    /// messages as a person.
    ///
    /// # Errors
    ///
    /// Returns the usage error that the person sees, or the help or version text.
    fn read(arguments: &[impl AsRef<OsStr>]) -> Result<Self, clap::Error> {
        let cli = Self::try_parse_from(arguments.iter().map(AsRef::as_ref))
            .map_err(|error| Self::refuse_an_unknown_first_word(arguments).unwrap_or(error))?;
        cli.refuse_ports_before_a_subcommand()?;
        Ok(cli)
    }

    /// Gives the error for a first word that is not a subcommand and not ports,
    /// for example `kil`.
    ///
    /// clap reads such a word as the ports. Thus its error does not name the
    /// subcommands, or it blames the correct word that follows.
    ///
    /// The second parse takes each text as the ports, and it ignores the other
    /// errors, thus it can find the first word.
    ///
    /// Returns `None` when the error of clap is correct: there is no such word, or
    /// the word is a range in the wrong order.
    fn refuse_an_unknown_first_word(arguments: &[impl AsRef<OsStr>]) -> Option<clap::Error> {
        let mut command = Self::command();
        let matches = command
            .clone()
            .ignore_errors(true)
            // With these two flags on, `kil --help` gives no word.
            .disable_help_flag(true)
            .disable_version_flag(true)
            .mut_arg("ports", |ports| {
                ports.value_parser(clap::value_parser!(String))
            })
            .try_get_matches_from(arguments.iter().map(AsRef::as_ref))
            .ok()?;
        let word = matches.get_one::<String>("ports")?;
        // A reversed range keeps the message of clap, which gives the correct order.
        let Err(reason @ PortRangeError::NotPorts) = word.parse::<PortRange>() else {
            return None;
        };
        let subcommands = command
            .get_subcommands()
            .map(|subcommand| format!("`{}`", subcommand.get_name()))
            .collect::<Vec<_>>()
            .join(" or ");
        Some(command.error(
            ErrorKind::InvalidSubcommand,
            format!(
                "`{word}` is not a subcommand, and {reason}. Or write a subcommand: {subcommands}"
            ),
        ))
    }

    /// Makes sure that no ports come before a subcommand.
    ///
    /// A subcommand does not read these ports. If it ignores them, `list`
    /// shows the wrong rows, and `kill` can have a target that the ports exclude.
    ///
    /// `args_conflicts_with_subcommands` of clap is not the correct rule, because it
    /// also refuses `portcul --refresh 1 list`.
    ///
    /// # Errors
    ///
    /// Returns a usage error that gives the correct command line.
    fn refuse_ports_before_a_subcommand(&self) -> Result<(), clap::Error> {
        let (Some(ports), Some(command)) = (self.ports, &self.command) else {
            return Ok(());
        };
        let correct = match command {
            Command::List { .. } => format!("`portcul list {ports}`"),
            Command::Kill { .. } => "`portcul kill <PORT>`, with one port".to_string(),
        };
        Err(Self::command().error(
            ErrorKind::ArgumentConflict,
            format!("the ports `{ports}` cannot come before a subcommand. Write {correct}"),
        ))
    }
}

/// The shortest refresh interval that the TUI accepts.
///
/// A shorter interval makes the loop read the sockets and redraw with almost
/// no pause, and a zero interval keeps one CPU busy.
const MIN_REFRESH: Duration = Duration::from_millis(100);

#[derive(Subcommand)]
enum Command {
    /// Kill all processes listening on a TCP port
    Kill {
        /// TCP port number to kill processes on
        port: u16,
        /// Skip confirmation prompt
        #[arg(short, long)]
        yes: bool,
    },
    /// List processes listening on TCP ports, and processes with UDP ports
    List {
        /// Only show processes on this port, for example 8080, or on the ports of
        /// this range, for example 3000-3999, TCP and UDP
        ports: Option<PortRange>,
    },
}

fn main() -> Result<()> {
    let arguments = std::env::args_os().collect::<Vec<_>>();
    let cli = Cli::read(&arguments).unwrap_or_else(|error| error.exit());

    match cli.command {
        Some(Command::Kill { port, yes }) => cmd_kill(port, yes),
        Some(Command::List { ports }) => cmd_list(ports),
        None if io::stdout().is_terminal() => cmd_tui(cli.refresh, cli.ports),
        // The TUI draws on standard output, thus only a terminal can show it.
        None => cmd_list(cli.ports),
    }
}

/// Runs the TUI (default when no subcommand given and standard output is a
/// terminal). With `ports`, it shows only the processes on these ports.
fn cmd_tui(refresh: Duration, ports: Option<PortRange>) -> Result<()> {
    // Collect initial data before entering TUI
    let listeners = match collect_listeners() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
    };

    // The session erases the screen when it enters, and it restores the
    // terminal when it drops, on an error, and on a panic.
    let mut session = altscreen::RatatuiSession::enter(altscreen::Options::default())?;
    let state = AppState::new(listeners).on_ports(ports);
    run_app(session.terminal(), refresh, state)
}

/// Kills all processes that listen on a given TCP port (CLI mode).
///
/// After the confirmation, it reads the list again and sends SIGTERM only to
/// each process that still listens on the port. With `--yes` there is no
/// prompt, so it uses the list that it read at the start.
fn cmd_kill(port: u16, yes: bool) -> Result<()> {
    let listeners = collect_listeners()?;
    let targets = kill_candidates(&listeners, port);

    if targets.is_empty() {
        eprintln!("{}", format_no_candidate(&listeners, port));
        std::process::exit(1);
    }

    if yes {
        // Non-interactive: kill immediately
        kill_targets(&targets, &listeners, send_sigterm)?;
    } else {
        // Interactive: show processes and ask for confirmation.
        // Print one line per address so output is easy to grep/pipe.
        println!("{}", format_kill_header(&targets, port));
        for listener in &targets {
            for address in &listener.addresses {
                println!("{}", format_process_line(listener, address));
            }
        }
        println!();

        eprint!("{}", format_kill_prompt(&targets));
        io::stderr().flush()?;

        let mut input = String::new();
        io::stdin().read_line(&mut input)?;

        kill_after_confirmation(&targets, &input, collect_listeners, send_sigterm)?;
    }

    Ok(())
}

/// Sends SIGTERM to the process `pid`.
///
/// # Errors
///
/// Returns the error of [`kill_process`].
fn send_sigterm(pid: Pid) -> Result<()> {
    kill_process(pid, KillSignal::Term)
}

/// Lists the processes that listen on a TCP port or have a UDP port (CLI mode).
/// With `ports`, it lists only the processes on these ports.
///
/// A reader that closes the pipe before the end of the table, as `head -1` can do,
/// is not an error.
///
/// # Errors
///
/// Returns an error when the read of the sockets fails, or when the table is
/// incomplete because of a different failure of the write.
fn cmd_list(ports: Option<PortRange>) -> Result<()> {
    let listeners = keep_ports(collect_listeners()?, ports);

    if listeners.is_empty() {
        eprintln!("{}", format_no_rows(ports));
        std::process::exit(1);
    }

    let table = format_table(&listeners.iter().collect::<Vec<_>>());
    match io::stdout().write_all(table.as_bytes()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        written => written.context("cannot write the list"),
    }
}

/// Runs the main application loop.
///
/// # Errors
///
/// Returns an error if terminal drawing or event polling fails.
fn run_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    tick_rate: Duration,
    mut state: AppState,
) -> Result<()> {
    loop {
        terminal.draw(|f| ui::render(f, &mut state))?;

        if event::poll(tick_rate)? {
            if let Some(key) = pressed_key(event::read()?) {
                if handle_key(&mut state, key, collect_listeners, kill_process).is_break() {
                    break;
                }
            }
        } else {
            // Tick elapsed without input - auto-refresh
            refresh_listeners(&mut state, collect_listeners);
        }
    }

    Ok(())
}

/// Changes `state` for one key press, and tells whether the app continues.
///
/// While the user types the filter, [`handle_filter_key`] gets each key but
/// Ctrl+C. While the confirmation dialog is open, `y` confirms it, Ctrl+C exits
/// the app, and each other key cancels the dialog. After a confirmation, the
/// function reads the list again through `read_listeners`, so `kill` gets only
/// the process that the user confirmed (see [`AppState::confirm_kill`]). No
/// other key reaches `kill`.
///
/// Returns [`ControlFlow::Break`] when the key exits the app.
fn handle_key(
    state: &mut AppState,
    key: KeyEvent,
    read_listeners: impl Fn() -> Result<Vec<ListeningProcess>>,
    kill: impl FnOnce(Pid, KillSignal) -> Result<()>,
) -> ControlFlow<()> {
    // Ctrl+C exits the app, also during a confirmation.
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return ControlFlow::Break(());
    }

    if let KillConfirm::Pending { pid, .. } = &state.kill_confirm {
        let pid = *pid;
        match key.code {
            // Read the list again, so the signal goes only to the process that
            // the user confirmed.
            KeyCode::Char('y') | KeyCode::Char('Y') => match read_listeners() {
                Ok(fresh) => {
                    if state.confirm_kill(fresh, kill) {
                        refresh_listeners(state, read_listeners);
                    }
                }
                Err(e) => {
                    state.kill_confirm = KillConfirm::Result {
                        message: format!(
                            "Cannot read the listeners, so nothing was sent to PID {pid}: {e}"
                        ),
                        is_error: true,
                    };
                }
            },
            // n, Esc, and each other key cancel the dialog.
            _ => state.kill_confirm = KillConfirm::None,
        }
        return ControlFlow::Continue(());
    }

    // Clear result messages, then fall through to process the key normally
    if matches!(state.kill_confirm, KillConfirm::Result { .. }) {
        state.kill_confirm = KillConfirm::None;
    }

    if state.is_typing_filter() {
        handle_filter_key(state, key);
        return ControlFlow::Continue(());
    }

    match key.code {
        KeyCode::Esc if state.has_filter() => state.clear_filter(),
        KeyCode::Char('q') | KeyCode::Esc => return ControlFlow::Break(()),
        KeyCode::Up | KeyCode::Char('k') => state.select_previous(),
        KeyCode::Down | KeyCode::Char('j') => state.select_next(),
        KeyCode::Enter | KeyCode::Char('d') | KeyCode::Delete => {
            state.ask_to_kill(KillSignal::Term);
        }
        // The only key that asks to send SIGKILL.
        KeyCode::Char('D') => state.ask_to_kill(KillSignal::Kill),
        KeyCode::Char('r') => refresh_listeners(state, read_listeners),
        KeyCode::Char('/') => state.start_filter(),
        _ => {}
    }
    ControlFlow::Continue(())
}

/// Changes the filter for one key press, while the user types it.
///
/// Each character is text, also the letter of a command such as `q` or `d`.
/// Backspace removes the last character, and the arrow keys move the selection.
/// Enter keeps the filter, Esc clears it, and each of the two returns to the
/// normal keys. Each other key does nothing, also a character with Ctrl or Alt.
fn handle_filter_key(state: &mut AppState, key: KeyEvent) {
    let not_text = KeyModifiers::CONTROL | KeyModifiers::ALT;
    match key.code {
        KeyCode::Char(c) if !key.modifiers.intersects(not_text) => state.push_filter(c),
        KeyCode::Backspace => state.pop_filter(),
        KeyCode::Up => state.select_previous(),
        KeyCode::Down => state.select_next(),
        KeyCode::Enter => state.keep_filter(),
        KeyCode::Esc => state.clear_filter(),
        _ => {}
    }
}

/// Returns the key of `event` when the event is a key press.
///
/// On Windows, crossterm reports a press and a release for each key. Only the
/// press counts, so one key moves the selection one row, and the release of
/// `d` does not cancel the dialog that its press opened.
fn pressed_key(event: Event) -> Option<KeyEvent> {
    match event {
        Event::Key(key) if key.kind == KeyEventKind::Press => Some(key),
        _ => None,
    }
}

/// Refreshes the listener list in the app state through `read_listeners`.
fn refresh_listeners(
    state: &mut AppState,
    read_listeners: impl FnOnce() -> Result<Vec<ListeningProcess>>,
) {
    match read_listeners() {
        Ok(listeners) => {
            state.refresh(listeners);
            state.refresh_error = None;
        }
        Err(e) => {
            state.refresh_error = Some(format!("{e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use buildinfo::version_string;
    use std::cell::RefCell;
    use std::ops::ControlFlow;
    use std::time::Duration;

    use clap::{CommandFactory, Parser};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use ratatui::{backend::TestBackend, Terminal};

    use super::{handle_key, pressed_key, Cli};
    use crate::process::{KillSignal, ListeningProcess, Pid, Port};
    use crate::ui::{self, AppState, KillConfirm};

    /// A process that listens on `port` of one address.
    fn process(pid: u32, name: &str, port: u16) -> ListeningProcess {
        ListeningProcess {
            pid: Pid::try_from(pid).unwrap(),
            name: name.to_string(),
            port: Port::tcp(port),
            addresses: vec!["0.0.0.0".to_string()],
        }
    }

    /// The one process that [`Keyboard::new`] shows.
    fn server() -> ListeningProcess {
        process(100, "server", 8080)
    }

    /// Presses keys on a state with a list of processes, and records each
    /// kill. No kill reaches a real process, and each process always stays in
    /// the list, as a process does that ignores the signal.
    struct Keyboard {
        state: AppState,
        /// The processes that each new read of the list gives.
        listeners: Vec<ListeningProcess>,
        sent: RefCell<Vec<(Pid, KillSignal)>>,
    }

    impl Keyboard {
        /// A list that holds only [`server`].
        fn new() -> Self {
            Self::with_list(vec![server()])
        }

        fn with_list(listeners: Vec<ListeningProcess>) -> Self {
            Self {
                state: AppState::new(listeners.clone()),
                listeners,
                sent: RefCell::new(Vec::new()),
            }
        }

        /// The table that `portcul <ports>` shows for `listeners`.
        fn on_ports(ports: &str, listeners: Vec<ListeningProcess>) -> Self {
            let mut keyboard = Self::with_list(listeners);
            let ports = ports.parse().expect("a port or a range");
            keyboard.state = keyboard.state.on_ports(Some(ports));
            keyboard
        }

        /// Presses `code` with the modifiers that crossterm gives for it on
        /// Unix: Shift for an uppercase letter, and none for each other key.
        fn press(&mut self, code: KeyCode) -> ControlFlow<()> {
            let modifiers = match code {
                KeyCode::Char(c) if c.is_uppercase() => KeyModifiers::SHIFT,
                _ => KeyModifiers::NONE,
            };
            self.press_with(code, modifiers)
        }

        fn press_with(&mut self, code: KeyCode, modifiers: KeyModifiers) -> ControlFlow<()> {
            handle_key(
                &mut self.state,
                KeyEvent::new(code, modifiers),
                || Ok(self.listeners.clone()),
                |pid, signal| {
                    self.sent.borrow_mut().push((pid, signal));
                    Ok(())
                },
            )
        }

        /// Presses the key of each character of `text`. No key can exit the
        /// app.
        fn type_text(&mut self, text: &str) {
            for c in text.chars() {
                assert!(
                    self.press(KeyCode::Char(c)).is_continue(),
                    "{c:?} of {text:?} must not exit the app"
                );
            }
        }

        /// Draws the state on a screen of `columns` columns.
        fn draw(&mut self, columns: u16) -> TestBackend {
            let mut terminal = Terminal::new(TestBackend::new(columns, ROWS)).unwrap();
            terminal
                .draw(|frame| ui::render(frame, &mut self.state))
                .unwrap();
            terminal.backend().clone()
        }

        /// The lines of the screen, with no border and no space at the ends.
        fn screen(&mut self) -> Vec<String> {
            let backend = self.draw(COLUMNS);
            let buffer = backend.buffer();
            (0..ROWS)
                .map(|y| {
                    let line: String = (0..COLUMNS).map(|x| buffer[(x, y)].symbol()).collect();
                    line.trim_matches(['│', ' ']).to_string()
                })
                .collect()
        }

        /// The title of the table, which is on the first line of the screen.
        fn title(&mut self) -> String {
            let line = self.screen().swap_remove(0);
            line.trim_matches(['┌', '─', '┐', ' ']).to_string()
        }

        /// The help footer, which is on the last line of the screen.
        fn footer(&mut self) -> String {
            self.screen().pop().unwrap()
        }

        /// The port of the selected row.
        fn selected_port(&self) -> Option<u16> {
            self.state
                .selected_listener()
                .map(|listener| listener.port.number)
        }

        /// The port of each row that the table shows, from top to bottom.
        fn shown_ports(&mut self) -> Vec<u16> {
            self.screen()
                .iter()
                .filter_map(|line| {
                    line.trim_start_matches(SELECTED)
                        .split_whitespace()
                        .next()?
                        .parse()
                        .ok()
                })
                .collect()
        }

        fn sent(&self) -> Vec<(Pid, KillSignal)> {
            self.sent.borrow().clone()
        }

        fn asks(&self) -> bool {
            matches!(self.state.kill_confirm, KillConfirm::Pending { .. })
        }
    }

    /// The size of the screen that [`Keyboard::screen`] reads.
    const COLUMNS: u16 = 80;
    const ROWS: u16 = 12;

    /// The marker before the selected row.
    const SELECTED: &str = ">";

    /// Four processes, in the order of their ports.
    fn four_processes() -> Vec<ListeningProcess> {
        vec![
            process(10, "nginx", 80),
            process(20, "node", 3000),
            process(30, "Café 日本語", 5432),
            process(40, "Node Helper", 8080),
        ]
    }

    #[test]
    fn test_a_filter_shows_the_rows_that_match_the_name_or_the_port() {
        for (text, ports) in [
            ("", vec![80, 3000, 5432, 8080]),
            // The case of the text and of the name makes no difference.
            ("node", vec![3000, 8080]),
            ("NODE", vec![3000, 8080]),
            ("CAFÉ", vec![5432]),
            ("本", vec![5432]),
            // A space is text, because a name can hold a space.
            ("node h", vec![8080]),
            // A part of the port is sufficient.
            ("80", vec![80, 8080]),
            ("5432", vec![5432]),
            // The PID and the address are not part of the filter.
            ("20", vec![]),
            ("0.0", vec![]),
        ] {
            let mut keyboard = Keyboard::with_list(four_processes());
            keyboard.type_text("/");
            keyboard.type_text(text);
            assert_eq!(keyboard.shown_ports(), ports, "{text:?}");
        }
    }

    #[test]
    fn test_each_key_of_a_filter_changes_the_table_at_once() {
        let mut keyboard = Keyboard::with_list(four_processes());
        let mut seen = Vec::new();
        for c in "/ngi".chars() {
            keyboard.type_text(&c.to_string());
            seen.push(keyboard.shown_ports());
        }
        assert_eq!(
            seen,
            [
                vec![80, 3000, 5432, 8080],
                vec![80, 3000, 8080],
                vec![80],
                vec![80]
            ]
        );
    }

    #[test]
    fn test_a_command_key_is_text_in_the_filter_mode() {
        for c in ['q', 'j', 'k', 'r', 'd', 'D', '/', 'y'] {
            let named = process(50, &format!("a {c} b"), 9000);
            let mut keyboard = Keyboard::with_list(vec![server(), named]);
            keyboard.type_text(&format!("/a {c}"));
            assert_eq!(keyboard.shown_ports(), [9000], "{c:?} must be text");
            assert!(!keyboard.asks(), "{c:?} must open no dialog");
        }
    }

    #[test]
    fn test_a_key_with_ctrl_or_alt_is_not_text_of_the_filter() {
        for modifier in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            let mut keyboard = Keyboard::with_list(four_processes());
            keyboard.type_text("/n");
            assert!(keyboard
                .press_with(KeyCode::Char('x'), modifier)
                .is_continue());
            assert_eq!(keyboard.shown_ports(), [80, 3000, 8080], "{modifier:?}");
        }
    }

    /// The port of each of the [`four_processes`].
    const ALL_PORTS: [u16; 4] = [80, 3000, 5432, 8080];

    #[test]
    fn test_esc_clears_the_filter_and_returns_to_the_normal_keys() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/node");
        assert!(keyboard.press(KeyCode::Esc).is_continue());
        assert_eq!(keyboard.shown_ports(), ALL_PORTS);

        assert!(keyboard.press(KeyCode::Char('q')).is_break());
    }

    #[test]
    fn test_enter_keeps_the_filter_and_esc_then_clears_it() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/node");
        assert!(keyboard.press(KeyCode::Enter).is_continue());
        assert!(!keyboard.asks(), "Enter must only end the filter mode");
        assert_eq!(keyboard.shown_ports(), [3000, 8080]);

        assert!(
            keyboard.press(KeyCode::Esc).is_continue(),
            "the first Esc must clear the filter, and not exit the app"
        );
        assert_eq!(keyboard.shown_ports(), ALL_PORTS);
        assert!(keyboard.press(KeyCode::Esc).is_break());
    }

    #[test]
    fn test_q_exits_the_app_with_a_kept_filter() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/node");
        let _ = keyboard.press(KeyCode::Enter);
        assert!(keyboard.press(KeyCode::Char('q')).is_break());
    }

    #[test]
    fn test_enter_with_no_text_leaves_no_filter() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/");
        assert!(keyboard.press(KeyCode::Enter).is_continue());
        assert!(!keyboard.asks());
        assert_eq!(keyboard.shown_ports(), ALL_PORTS);
        assert!(keyboard.press(KeyCode::Esc).is_break());
    }

    #[test]
    fn test_a_kill_key_after_a_kept_filter_kills_the_row_that_the_table_shows() {
        // With the filter, the second row is the fourth process of the list.
        let kills = KILL_KEYS.map(|key| (key, KillSignal::Term));
        for (key, signal) in [&kills[..], &[(FORCE_KILL_KEY, KillSignal::Kill)]].concat() {
            let mut keyboard = Keyboard::with_list(four_processes());
            keyboard.type_text("/node");
            let _ = keyboard.press(KeyCode::Enter);
            keyboard.type_text("j");
            let _ = keyboard.press(key);
            assert!(keyboard.asks(), "{key:?} must open the dialog");
            keyboard.type_text("y");

            let node_helper = Pid::try_from(40_u32).unwrap();
            assert_eq!(keyboard.sent(), [(node_helper, signal)], "{key:?}");
            assert_eq!(keyboard.shown_ports(), [3000, 8080], "the filter stays");
        }
    }

    #[test]
    fn test_a_kill_key_sends_nothing_when_no_row_matches_the_filter() {
        for key in KILL_KEYS.into_iter().chain([FORCE_KILL_KEY]) {
            let mut keyboard = Keyboard::with_list(four_processes());
            keyboard.type_text("/no such name");
            let _ = keyboard.press(KeyCode::Enter);
            assert!(keyboard.press(key).is_continue());
            assert!(!keyboard.asks(), "{key:?} has no row to kill");
            // A dialog needs this key to send the signal.
            keyboard.type_text("y");
            assert_eq!(keyboard.sent(), []);
        }
    }

    #[test]
    fn test_delete_opens_no_dialog_in_the_filter_mode() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/node");
        assert!(keyboard.press(KeyCode::Delete).is_continue());
        assert!(!keyboard.asks());
        assert_eq!(keyboard.shown_ports(), [3000, 8080]);
    }

    #[test]
    fn test_backspace_removes_the_last_character_of_the_filter() {
        let mut keyboard = Keyboard::with_list(four_processes());
        // `語` is one character of three bytes.
        keyboard.type_text("/本x語");
        assert_eq!(keyboard.shown_ports(), []);
        let _ = keyboard.press(KeyCode::Backspace);
        assert_eq!(keyboard.shown_ports(), []);
        let _ = keyboard.press(KeyCode::Backspace);
        assert_eq!(keyboard.shown_ports(), [5432]);
        let _ = keyboard.press(KeyCode::Backspace);
        assert_eq!(keyboard.shown_ports(), ALL_PORTS);

        // With no text left, the filter mode continues, so a letter is text.
        assert!(keyboard.press(KeyCode::Backspace).is_continue());
        keyboard.type_text("q");
        assert_eq!(keyboard.shown_ports(), []);
    }

    #[test]
    fn test_slash_continues_a_kept_filter() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/node");
        let _ = keyboard.press(KeyCode::Enter);
        keyboard.type_text("/ h");
        assert_eq!(keyboard.shown_ports(), [8080]);
    }

    #[test]
    fn test_a_refresh_keeps_the_filter() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/node");
        let _ = keyboard.press(KeyCode::Enter);
        keyboard.listeners = vec![process(60, "nginx", 443), process(70, "node", 4000)];
        keyboard.type_text("r");
        assert_eq!(keyboard.shown_ports(), [4000]);
    }

    #[test]
    fn test_the_selection_stays_on_its_row_while_the_filter_shows_it() {
        let mut keyboard = Keyboard::with_list(four_processes());
        let _ = keyboard.press(KeyCode::Up); // wraps to the last row
        assert_eq!(keyboard.selected_port(), Some(8080));
        for c in "/node".chars() {
            keyboard.type_text(&c.to_string());
            assert_eq!(keyboard.selected_port(), Some(8080), "after {c:?}");
        }
        let _ = keyboard.press(KeyCode::Esc);
        assert_eq!(keyboard.selected_port(), Some(8080), "after Esc");
    }

    #[test]
    fn test_the_selection_moves_to_the_first_row_when_the_filter_hides_its_row() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("jj");
        assert_eq!(keyboard.selected_port(), Some(5432));
        keyboard.type_text("/node");
        assert_eq!(keyboard.selected_port(), Some(3000));

        keyboard.type_text("x");
        assert_eq!(keyboard.selected_port(), None);
        let _ = keyboard.press(KeyCode::Backspace);
        assert_eq!(keyboard.selected_port(), Some(3000));
    }

    #[test]
    fn test_the_arrow_keys_move_the_selection_in_the_filter_mode() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/node");
        assert_eq!(keyboard.selected_port(), Some(3000));
        for key in [KeyCode::Down, KeyCode::Up] {
            let _ = keyboard.press(key);
            assert_eq!(keyboard.selected_port(), Some(8080), "{key:?}");
            let _ = keyboard.press(key);
            assert_eq!(keyboard.selected_port(), Some(3000), "{key:?}");
        }
        assert_eq!(keyboard.shown_ports(), [3000, 8080]);
    }

    #[test]
    fn test_a_filter_shows_each_matching_row_of_a_table_that_scrolled() {
        // More rows than the screen has, with a match at each end.
        let mut listeners = vec![process(1, "match", 1000)];
        listeners.extend((2..40).map(|n| process(n, "server", 2000 + u16::try_from(n).unwrap())));
        listeners.push(process(40, "match", 3000));

        let mut keyboard = Keyboard::with_list(listeners);
        let _ = keyboard.press(KeyCode::Up); // wraps to the last row
        assert!(
            !keyboard.shown_ports().contains(&1000),
            "the table scrolled"
        );

        keyboard.type_text("/match");
        assert_eq!(keyboard.shown_ports(), [1000, 3000]);
        assert_eq!(keyboard.selected_port(), Some(3000));
    }

    #[test]
    fn test_a_key_that_changes_no_row_does_not_move_a_table_that_scrolled() {
        // Each process is a `server`, thus the filter `s` hides no row.
        for key in [KeyCode::Esc, KeyCode::Backspace, KeyCode::Char('s')] {
            let listeners = (1..40)
                .map(|n| process(n, "server", 2000 + u16::try_from(n).unwrap()))
                .collect();
            let mut keyboard = Keyboard::with_list(listeners);
            let _ = keyboard.press(KeyCode::Up); // wraps to the last row
            let view = keyboard.shown_ports();
            let _ = keyboard.press(KeyCode::Up);
            assert_eq!(keyboard.shown_ports(), view, "the last row stays visible");
            assert_eq!(keyboard.selected_port(), Some(2038));

            keyboard.type_text("/");
            let _ = keyboard.press(key);
            assert_eq!(keyboard.shown_ports(), view, "{key:?}");
            assert_eq!(keyboard.selected_port(), Some(2038), "{key:?}");
        }
    }

    #[test]
    fn test_the_title_shows_the_filter() {
        let mut keyboard = Keyboard::with_list(four_processes());
        assert_eq!(keyboard.title(), "Ports");
        keyboard.type_text("/");
        assert_eq!(keyboard.title(), "Ports - filter:");
        keyboard.type_text("NoDe");
        assert_eq!(keyboard.title(), "Ports - filter: NoDe");
        let _ = keyboard.press(KeyCode::Enter);
        assert_eq!(keyboard.title(), "Ports - filter: NoDe");
        let _ = keyboard.press(KeyCode::Esc);
        assert_eq!(keyboard.title(), "Ports");
    }

    #[test]
    fn test_the_cursor_is_after_the_filter_only_in_the_filter_mode() {
        let mut keyboard = Keyboard::with_list(four_processes());
        assert!(!keyboard.draw(COLUMNS).cursor_visible());

        // `本` is one character of two columns.
        keyboard.type_text("/日本");
        let screen = keyboard.draw(COLUMNS);
        assert!(screen.cursor_visible());
        let cursor = screen.cursor_position();
        assert_eq!(cursor.y, 0);
        assert_eq!(screen.buffer()[(cursor.x - 2, 0)].symbol(), "本");
        assert_eq!(screen.buffer()[(cursor.x, 0)].symbol(), " ");

        let _ = keyboard.press(KeyCode::Enter);
        assert!(!keyboard.draw(COLUMNS).cursor_visible());
    }

    #[test]
    fn test_a_long_filter_shows_its_end_and_the_cursor() {
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text(&format!("/{}z", "日本語".repeat(40)));
        for columns in 32..=COLUMNS {
            let screen = keyboard.draw(columns);
            assert!(screen.cursor_visible(), "{columns} columns");
            let cursor = screen.cursor_position();
            assert!(
                cursor.x < columns - 1,
                "{columns}: {cursor} is on the border"
            );
            assert_eq!(
                screen.buffer()[(cursor.x - 1, 0)].symbol(),
                "z",
                "{columns} columns"
            );
        }
        // A screen with no space for the filter has the cursor on the screen.
        for columns in 1..32 {
            let cursor = keyboard.draw(columns).cursor_position();
            assert!(cursor.x < columns, "{columns}: {cursor} is off the screen");
        }
    }

    #[test]
    fn test_the_footer_shows_the_keys_of_the_filter() {
        let mut keyboard = Keyboard::with_list(four_processes());
        assert_eq!(
            keyboard.footer(),
            "Up/Down navigate  d/Enter kill  D force kill  r refresh  / filter  q/Esc quit"
        );
        keyboard.type_text("/node");
        assert_eq!(
            keyboard.footer(),
            "Enter keep filter  Esc clear filter  Up/Down navigate"
        );
        let _ = keyboard.press(KeyCode::Enter);
        assert_eq!(
            keyboard.footer(),
            "Up/Down navigate  d/Enter kill  D force kill  r refresh  Esc clear  q quit"
        );
    }

    #[test]
    fn test_a_filter_with_no_match_does_not_say_that_no_process_has_a_port() {
        const NO_PORTS: &str = "No process listens on a TCP port or has a UDP port";
        const NO_MATCH: &str = "No process name or port matches the filter";
        let mut keyboard = Keyboard::with_list(four_processes());
        keyboard.type_text("/no such name");
        let screen = keyboard.screen().join("\n");
        assert!(screen.contains(NO_MATCH), "{screen}");
        assert!(screen.contains("Press Esc to clear the filter"), "{screen}");
        assert!(!screen.contains(NO_PORTS), "{screen}");

        let mut keyboard = Keyboard::with_list(vec![]);
        keyboard.type_text("/node");
        let screen = keyboard.screen().join("\n");
        assert!(screen.contains(NO_PORTS), "{screen}");
        assert!(!screen.contains(NO_MATCH), "{screen}");
    }

    #[test]
    fn test_the_table_shows_only_the_ports_of_the_command_line() {
        for (ports, shown) in [
            ("80", vec![80]),
            ("3000-5432", vec![3000, 5432]),
            ("81-2999", vec![]),
            ("0-65535", ALL_PORTS.to_vec()),
        ] {
            let mut keyboard = Keyboard::on_ports(ports, four_processes());
            assert_eq!(keyboard.shown_ports(), shown, "{ports}");
            assert_eq!(keyboard.selected_port(), shown.first().copied(), "{ports}");
        }
    }

    #[test]
    fn test_a_refresh_keeps_the_ports_of_the_command_line() {
        let mut keyboard = Keyboard::on_ports("3000-3999", vec![process(10, "nginx", 80)]);
        assert_eq!(keyboard.shown_ports(), []);
        keyboard.listeners = four_processes();
        keyboard.type_text("r");
        assert_eq!(keyboard.shown_ports(), [3000]);
        assert_eq!(keyboard.selected_port(), Some(3000));
    }

    #[test]
    fn test_a_filter_and_esc_keep_the_ports_of_the_command_line() {
        let mut keyboard = Keyboard::on_ports("80-5432", four_processes());
        keyboard.type_text("/node");
        assert_eq!(keyboard.shown_ports(), [3000]);
        assert!(keyboard.press(KeyCode::Esc).is_continue());
        assert_eq!(keyboard.shown_ports(), [80, 3000, 5432]);
        assert!(keyboard.press(KeyCode::Esc).is_break());
    }

    #[test]
    fn test_a_kill_with_ports_stops_the_row_that_the_table_shows() {
        // With the ports, the second row is the third process of the list.
        let mut keyboard = Keyboard::on_ports("3000-5432", four_processes());
        keyboard.type_text("jdy");
        let selected = Pid::try_from(30_u32).unwrap();
        assert_eq!(keyboard.sent(), [(selected, KillSignal::Term)]);
        assert_eq!(keyboard.shown_ports(), [3000, 5432], "the ports stay");
    }

    #[test]
    fn test_the_title_shows_the_ports_of_the_command_line() {
        assert_eq!(
            Keyboard::on_ports("8080-8080", four_processes()).title(),
            "Ports: 8080"
        );
        let mut keyboard = Keyboard::on_ports("3000-5432", four_processes());
        assert_eq!(keyboard.title(), "Ports: 3000-5432");
        keyboard.type_text("/node");
        assert_eq!(keyboard.title(), "Ports: 3000-5432 - filter: node");
    }

    #[test]
    fn test_a_long_filter_after_the_ports_shows_its_end_and_the_cursor() {
        let mut keyboard = Keyboard::on_ports("10000-65535", four_processes());
        keyboard.type_text(&format!("/{}z", "日本語".repeat(40)));
        for columns in 1..=COLUMNS {
            let screen = keyboard.draw(columns);
            let cursor = screen.cursor_position();
            assert!(cursor.x < columns, "{columns}: {cursor} is off the screen");
            if columns >= 40 {
                let before = screen.buffer()[(cursor.x - 1, 0)].symbol();
                assert_eq!(before, "z", "{columns} columns");
            }
        }
        assert!(keyboard
            .title()
            .starts_with("Ports: 10000-65535 - filter: "));
    }

    #[test]
    fn test_an_empty_table_names_the_ports_of_the_command_line() {
        for (ports, message) in [
            ("9000", "No processes found on port 9000"),
            ("9000-9999", "No processes found on ports 9000-9999"),
        ] {
            let mut keyboard = Keyboard::on_ports(ports, four_processes());
            assert!(keyboard.screen().iter().any(|line| line == message));
            // No text can match a table with no process, thus the filter is not
            // the cause.
            keyboard.type_text("/node");
            assert!(keyboard.screen().iter().any(|line| line == message));
        }
    }

    /// Each key that opens the usual kill dialog.
    const KILL_KEYS: [KeyCode; 3] = [KeyCode::Char('d'), KeyCode::Enter, KeyCode::Delete];

    /// The key that opens the force-kill dialog: Shift+D.
    const FORCE_KILL_KEY: KeyCode = KeyCode::Char('D');

    #[test]
    fn test_a_kill_key_sends_nothing_before_the_confirmation() {
        for key in KILL_KEYS {
            let mut keyboard = Keyboard::new();
            assert!(keyboard.press(key).is_continue());
            assert!(keyboard.asks(), "{key:?} must open the dialog");
            assert_eq!(keyboard.sent(), []);
        }
    }

    #[test]
    fn test_y_confirms_the_kill() {
        for confirm in ['y', 'Y'] {
            let mut keyboard = Keyboard::new();
            let _ = keyboard.press(KeyCode::Char('d'));
            assert!(keyboard.press(KeyCode::Char(confirm)).is_continue());
            assert_eq!(keyboard.sent(), [(server().pid, KillSignal::Term)]);
        }
    }

    #[test]
    fn test_shift_d_sends_sigkill_after_a_confirmation() {
        let mut keyboard = Keyboard::new();
        assert!(keyboard.press(FORCE_KILL_KEY).is_continue());
        assert!(keyboard.asks(), "D must open the dialog");
        assert_eq!(keyboard.sent(), [], "D must wait for the confirmation");

        assert!(keyboard.press(KeyCode::Char('y')).is_continue());
        assert_eq!(keyboard.sent(), [(server().pid, KillSignal::Kill)]);
    }

    #[test]
    fn test_only_shift_d_sends_sigkill() {
        // The process ignores each SIGTERM, so each second dialog is for a
        // process that got a SIGTERM before.
        for key in KILL_KEYS {
            let mut keyboard = Keyboard::new();
            for _ in 0..2 {
                let _ = keyboard.press(key);
                let _ = keyboard.press(KeyCode::Char('y'));
            }
            let sigterm = (server().pid, KillSignal::Term);
            assert_eq!(keyboard.sent(), [sigterm, sigterm], "{key:?}");
        }
    }

    #[test]
    fn test_each_other_key_cancels_the_dialog() {
        for cancel in [
            KeyCode::Char('n'),
            KeyCode::Esc,
            KeyCode::Char('q'),
            KeyCode::Char('d'),
            KeyCode::Enter,
            FORCE_KILL_KEY,
        ] {
            for open in [KeyCode::Char('d'), FORCE_KILL_KEY] {
                let mut keyboard = Keyboard::new();
                let _ = keyboard.press(open);
                assert!(keyboard.press(cancel).is_continue());
                assert!(!keyboard.asks(), "{cancel:?} must close the dialog");
                assert_eq!(keyboard.sent(), [], "{cancel:?} must send nothing");
            }
        }
    }

    #[test]
    fn test_ctrl_c_exits_the_app_also_during_a_confirmation() {
        let mut keyboard = Keyboard::new();
        let ctrl_c = (KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(keyboard.press_with(ctrl_c.0, ctrl_c.1).is_break());

        let _ = keyboard.press(KeyCode::Char('d'));
        assert!(keyboard.press_with(ctrl_c.0, ctrl_c.1).is_break());
        assert_eq!(keyboard.sent(), []);
    }

    #[test]
    fn test_q_and_esc_exit_the_app() {
        for key in [KeyCode::Char('q'), KeyCode::Esc] {
            assert!(Keyboard::new().press(key).is_break(), "{key:?} must exit");
        }
    }

    #[test]
    fn test_a_failed_read_after_the_confirmation_sends_nothing() {
        let mut keyboard = Keyboard::new();
        let _ = keyboard.press(KeyCode::Char('d'));
        let flow = handle_key(
            &mut keyboard.state,
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            || Err(anyhow::anyhow!("boom")),
            |_, _| panic!("no signal may go out after a failed read"),
        );
        assert!(flow.is_continue());
        match &keyboard.state.kill_confirm {
            KillConfirm::Result { message, is_error } => {
                assert!(is_error);
                assert!(message.contains("nothing was sent to PID 100"), "{message}");
            }
            other => panic!("expected a result, got {other:?}"),
        }
    }

    #[test]
    fn test_pressed_key_ignores_a_key_release() {
        let release = KeyEvent::new_with_kind(
            KeyCode::Char('j'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        );
        assert_eq!(pressed_key(Event::Key(release)), None);
    }

    #[test]
    fn test_pressed_key_gives_a_key_press() {
        let press =
            KeyEvent::new_with_kind(KeyCode::Char('j'), KeyModifiers::NONE, KeyEventKind::Press);
        assert_eq!(pressed_key(Event::Key(press)), Some(press));
    }

    #[test]
    fn test_refresh_refuses_an_interval_too_large_for_a_duration() {
        // Duration::from_secs_f64 panics on this value, after raw mode is on.
        assert!(Cli::try_parse_from(["portcul", "--refresh", "1e300"]).is_err());
    }

    #[test]
    fn test_refresh_refuses_an_interval_below_the_floor() {
        // A zero Duration makes event::poll return at once: 100% CPU.
        assert!(Cli::try_parse_from(["portcul", "--refresh", "1e-12"]).is_err());
        assert!(Cli::try_parse_from(["portcul", "--refresh", "0.05"]).is_err());
    }

    #[test]
    fn test_refresh_refuses_a_value_that_is_not_a_positive_number() {
        for value in ["0", "-1", "nan", "inf"] {
            let arg = format!("--refresh={value}");
            assert!(
                Cli::try_parse_from(["portcul", arg.as_str()]).is_err(),
                "{value} must be refused"
            );
        }
    }

    #[test]
    fn test_refresh_accepts_the_floor_and_the_default() {
        assert!(Cli::try_parse_from(["portcul", "--refresh", "0.1"]).is_ok());
        assert!(Cli::try_parse_from(["portcul"]).is_ok());
        let cli = Cli::try_parse_from(["portcul"]).unwrap();
        assert_eq!(cli.refresh, Duration::from_secs(2));
    }

    /// The message for a command line that `portcul` refuses.
    fn refusal(arguments: &[&str]) -> String {
        match Cli::read(&[&["portcul"], arguments].concat()) {
            Ok(_) => panic!("{arguments:?} must be refused"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn test_list_refuses_a_text_that_is_not_a_port_or_a_range() {
        for text in [
            "",
            "-",
            "3000-",
            "http",
            "80,443",
            "80-90-100",
            "3000 - 3999",
            "65536",
            "3000-65536",
            "8080.0",
            "３０００",
        ] {
            let message = refusal(&["list", "--", text]);
            for part in ["8080", "3000-3999", "65535"] {
                assert!(message.contains(part), "{text:?} needs {part}: {message}");
            }
        }
    }

    #[test]
    fn test_the_table_refuses_a_text_that_is_not_a_port_or_a_range() {
        for text in ["3000-", "65536", "lst"] {
            let message = refusal(&[text]);
            assert!(message.contains("3000-3999"), "{text:?}: {message}");
        }
    }

    #[test]
    fn test_list_gives_the_correct_form_of_a_range_that_starts_at_its_end() {
        for arguments in [&["list", "9001-9000"][..], &["9001-9000"]] {
            let message = refusal(arguments);
            assert!(message.contains("`9000-9001`"), "{message}");
            assert!(!message.contains("is not a subcommand"), "{message}");
        }
    }

    #[test]
    fn test_a_mistyped_word_gets_a_message_with_the_word_and_the_subcommands() {
        let cases: [(&[&str], &str); 7] = [
            (&["lst"], "lst"),
            (&["kil", "8080"], "kil"),
            (&["kil", "8080", "--yes"], "kil"),
            (&["kil", "--help"], "kil"),
            (&["--refresh", "1", "kil", "8080"], "kil"),
            (&["lst", "list"], "lst"),
            (&["3000-"], "3000-"),
        ];
        for (arguments, word) in cases {
            let message = refusal(arguments);
            let word = format!("`{word}`");
            for part in [&word, "`kill`", "`list`", "`8080`", "`3000-3999`"] {
                assert!(
                    message.contains(part),
                    "{arguments:?} needs {part}: {message}"
                );
            }
        }
    }

    #[test]
    fn test_a_correct_first_word_keeps_the_error_of_clap() {
        for (arguments, wrong) in [(["8080", "4000"], "'4000'"), (["kill", "http"], "'http'")] {
            let message = refusal(&arguments);
            assert!(message.contains(wrong), "{arguments:?}: {message}");
            assert!(
                !message.contains("is not a subcommand"),
                "{arguments:?}: {message}"
            );
        }
    }

    /// `portcul` refuses ports before a subcommand, thus the usage must not show
    /// the two together.
    #[test]
    fn test_the_usage_shows_the_ports_and_the_subcommands_apart() {
        let usage = Cli::command().render_usage().to_string();
        let lines: Vec<&str> = usage.lines().map(str::trim).collect();
        assert_eq!(
            lines,
            [
                "Usage: portcul [OPTIONS] [PORTS]",
                "portcul [OPTIONS] <COMMAND>"
            ]
        );
    }

    #[test]
    fn test_kill_accepts_one_port_and_no_range() {
        assert!(Cli::try_parse_from(["portcul", "kill", "3000"]).is_ok());
        assert!(Cli::try_parse_from(["portcul", "kill", "3000-3999"]).is_err());
    }

    #[test]
    fn test_the_help_and_the_package_describe_both_protocols() {
        const ABOUT: &str = "A pretty TUI for viewing and killing processes that listen on TCP \
            ports or have UDP ports";
        let mut command = Cli::command();
        let about = command.get_about().map(ToString::to_string);
        assert_eq!(about.as_deref(), Some(ABOUT));
        let help = command.render_long_help().to_string();
        assert!(help.contains("UDP ports"), "{help}");
        assert_eq!(env!("CARGO_PKG_DESCRIPTION"), ABOUT);
    }

    #[test]
    fn test_version_string_format() {
        let version = version_string!();
        assert!(
            version.contains('.'),
            "Version string should contain version number: {version}"
        );
        assert!(
            version.contains('(') && version.contains(')'),
            "Version string should contain git info in parentheses: {version}"
        );
        assert!(
            ["clean", "dirty", "(dev, unknown)"]
                .iter()
                .any(|state| version.contains(state)),
            "Version string should contain clean/dirty status, or the dev stamp: {version}"
        );
    }
}
