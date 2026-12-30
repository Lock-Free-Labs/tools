use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState},
    Frame,
};
use unicode_width::UnicodeWidthChar;

use crate::port_range::PortRange;
use crate::process::{
    format_no_rows, format_not_listening, keep_ports, matches_filter, still_listening, KillSignal,
    ListeningProcess, Pid, Port, COLUMN_NAMES,
};

/// Whether a kill confirmation dialog is active.
#[derive(Debug, Clone)]
pub enum KillConfirm {
    /// No confirmation dialog shown.
    None,
    /// Asking user to confirm killing a process with `signal`.
    Pending {
        pid: Pid,
        name: String,
        port: Port,
        signal: KillSignal,
    },
    /// Kill was attempted, showing result.
    Result { message: String, is_error: bool },
}

/// Application state for rendering.
pub struct AppState {
    /// Each process on [`AppState::ports`] that the last read of the sockets
    /// found. The table shows only the ones that
    /// [`AppState::visible_listeners`] gives.
    listeners: Vec<ListeningProcess>,
    /// The ports of the command line. The table never shows a different port, and
    /// no key changes them. `None` is each port.
    ports: Option<PortRange>,
    /// The text that the name or the port of each row contains. An empty text
    /// shows each process.
    filter: String,
    /// Whether the user types the filter now, so a letter is text and not a
    /// command.
    typing_filter: bool,
    /// Table selection state for ratatui. The index counts the visible rows.
    pub table_state: TableState,
    /// Current kill confirmation state.
    pub kill_confirm: KillConfirm,
    /// Error message from last refresh, if any.
    pub refresh_error: Option<String>,
}

impl AppState {
    /// Creates a new app state with an initial list of listeners.
    pub fn new(listeners: Vec<ListeningProcess>) -> Self {
        let mut table_state = TableState::default();
        if !listeners.is_empty() {
            table_state.select(Some(0));
        }
        Self {
            listeners,
            ports: None,
            filter: String::new(),
            typing_filter: false,
            table_state,
            kill_confirm: KillConfirm::None,
            refresh_error: None,
        }
    }

    /// Keeps only the processes on `ports`, now and after each refresh.
    #[must_use]
    pub fn on_ports(mut self, ports: Option<PortRange>) -> Self {
        self.ports = ports;
        let listeners = std::mem::take(&mut self.listeners);
        self.refresh(listeners);
        self
    }

    /// Returns the listeners that match the filter, one for each row of the
    /// table.
    fn visible_listeners(&self) -> impl Iterator<Item = &ListeningProcess> {
        self.listeners
            .iter()
            .filter(|listener| matches_filter(listener, &self.filter))
    }

    /// Returns the currently selected listener, if any.
    pub fn selected_listener(&self) -> Option<&ListeningProcess> {
        self.table_state
            .selected()
            .and_then(|i| self.visible_listeners().nth(i))
    }

    /// Returns `true` while the user types the filter.
    pub fn is_typing_filter(&self) -> bool {
        self.typing_filter
    }

    /// Starts the filter mode. The text of a filter that is there stays.
    pub fn start_filter(&mut self) {
        self.typing_filter = true;
    }

    /// Adds `c` to the end of the filter.
    pub fn push_filter(&mut self, c: char) {
        self.edit_filter(|filter| filter.push(c));
    }

    /// Removes the last character of the filter, if there is one.
    pub fn pop_filter(&mut self) {
        self.edit_filter(|filter| {
            filter.pop();
        });
    }

    /// Ends the filter mode, and keeps the text of the filter.
    pub fn keep_filter(&mut self) {
        self.typing_filter = false;
    }

    /// Ends the filter mode, removes the text of the filter, and thus shows each
    /// process again.
    pub fn clear_filter(&mut self) {
        self.typing_filter = false;
        self.edit_filter(String::clear);
    }

    /// Returns `true` when the filter has a text.
    pub fn has_filter(&self) -> bool {
        !self.filter.is_empty()
    }

    /// Changes the text of the filter through `edit`, and keeps the selection on
    /// the same row. When the filter hides that row, the function selects the
    /// first visible row. When the table shows the same rows as before, it does
    /// not scroll.
    fn edit_filter(&mut self, edit: impl FnOnce(&mut String)) {
        let row = self.selected_row();
        let rows = self.visible_rows();
        edit(&mut self.filter);
        if self.visible_rows() == rows {
            return;
        }
        self.select_row(row, 0);
        // The table never scrolls back to fill the screen. With the old offset,
        // it hides the matching rows above the selected one.
        *self.table_state.offset_mut() = 0;
    }

    /// Moves the selection up by one row.
    pub fn select_previous(&mut self) {
        let rows = self.visible_listeners().count();
        if rows == 0 {
            return;
        }
        let i = match self.table_state.selected() {
            Some(i) => {
                if i == 0 {
                    rows - 1
                } else {
                    i - 1
                }
            }
            None => 0,
        };
        self.table_state.select(Some(i));
    }

    /// Moves the selection down by one row.
    pub fn select_next(&mut self) {
        let rows = self.visible_listeners().count();
        if rows == 0 {
            return;
        }
        let i = match self.table_state.selected() {
            Some(i) => {
                if i >= rows - 1 {
                    0
                } else {
                    i + 1
                }
            }
            None => 0,
        };
        self.table_state.select(Some(i));
    }

    /// Opens the dialog that asks to send `signal` to the selected process.
    ///
    /// An empty list has no selected process, and no dialog opens.
    pub fn ask_to_kill(&mut self, signal: KillSignal) {
        if let Some(listener) = self.selected_listener() {
            self.kill_confirm = KillConfirm::Pending {
                pid: listener.pid,
                name: listener.name.clone(),
                port: listener.port,
                signal,
            };
        }
    }

    /// Sends the kill that the confirmation dialog asked for.
    ///
    /// `kill` gets the PID and the signal of the dialog.
    /// `fresh` is the list of listeners, read after the user confirmed. The
    /// signal goes out through `kill` only when `fresh` still has a row with
    /// the PID, the name, and the port of the dialog. Else the process exited,
    /// and the OS can give its PID to a different process, so nothing is sent.
    /// The state takes `fresh` as its list, and the dialog shows the result.
    ///
    /// Returns `true` when the signal went out.
    pub fn confirm_kill(
        &mut self,
        fresh: Vec<ListeningProcess>,
        kill: impl FnOnce(Pid, KillSignal) -> anyhow::Result<()>,
    ) -> bool {
        let KillConfirm::Pending {
            pid,
            name,
            port,
            signal,
        } = &self.kill_confirm
        else {
            return false;
        };
        let (pid, name, port, signal) = (*pid, name.clone(), *port, *signal);
        let listens = still_listening(&fresh, pid, &name, port);
        self.refresh(fresh);
        if !listens {
            self.kill_confirm = KillConfirm::Result {
                message: format_not_listening(&name, pid, port),
                is_error: true,
            };
            return false;
        }
        match kill(pid, signal) {
            Ok(()) => {
                self.kill_confirm = KillConfirm::Result {
                    message: format!("Sent {signal} to {name} (PID {pid})"),
                    is_error: false,
                };
                true
            }
            Err(e) => {
                self.kill_confirm = KillConfirm::Result {
                    message: format!("Failed to kill PID {pid}: {e}"),
                    is_error: true,
                };
                false
            }
        }
    }

    /// Refreshes the listener list, and keeps the selection on the same row. A
    /// process that is not on [`AppState::ports`] does not get into the list.
    ///
    /// When the selected row is gone, the selection stays at the same index, or
    /// moves to the last row when the table is now shorter.
    pub fn refresh(&mut self, new_listeners: Vec<ListeningProcess>) {
        let old_index = self.table_state.selected().unwrap_or(0);
        let row = self.selected_row();
        self.listeners = keep_ports(new_listeners, self.ports);
        self.select_row(row, old_index);
    }

    /// Returns the PID and the port of the selected row.
    ///
    /// The two together name a row, because one process can have more than one
    /// port.
    fn selected_row(&self) -> Option<(Pid, Port)> {
        self.selected_listener().map(|l| (l.pid, l.port))
    }

    /// Returns the PID and the port of each visible row, from top to bottom.
    fn visible_rows(&self) -> Vec<(Pid, Port)> {
        self.visible_listeners().map(|l| (l.pid, l.port)).collect()
    }

    /// Selects the visible row with the PID and the port of `row`.
    ///
    /// When no visible row has them, the function selects the row at `fallback`,
    /// or the last row when the table is shorter. A table with no row gets no
    /// selection.
    fn select_row(&mut self, row: Option<(Pid, Port)>, fallback: usize) {
        let index = self.visible_listeners().count().checked_sub(1).map(|last| {
            row.and_then(|(pid, port)| {
                self.visible_listeners()
                    .position(|l| l.pid == pid && l.port == port)
            })
            .unwrap_or(fallback.min(last))
        });
        self.table_state.select(index);
    }
}

/// Largest width of the address column: the tree prefix `└ ` (2 columns) and the
/// longest IPv6 address (39 columns).
const ADDRESS_COLUMN_WIDTH: u16 = 41;

/// Height of the help footer.
const HELP_FOOTER_HEIGHT: u16 = 1;

/// Height of the status bar (for kill confirmation / errors).
const STATUS_BAR_HEIGHT: u16 = 1;

/// Renders the full UI.
pub fn render(frame: &mut Frame, state: &mut AppState) {
    let [table, status_bar, help_footer] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(STATUS_BAR_HEIGHT),
            Constraint::Length(HELP_FOOTER_HEIGHT),
        ])
        .areas(frame.area());

    render_table(frame, table, state);
    render_status_bar(frame, status_bar, state);
    render_help_footer(frame, help_footer, state);
}

/// Formats the title of the table for `columns` columns, with the ports of the
/// command line and with the filter, when there is one.
///
/// The cursor of the filter mode belongs directly after the title, so the title
/// leaves one column for it. A filter that is too long loses its start, because
/// the user types at its end.
fn table_title(state: &AppState, columns: u16) -> Line<'static> {
    let mut title = Line::from(" Ports");
    if let Some(ports) = state.ports {
        title.push_span(format!(": {ports}"));
    }
    if state.typing_filter || state.has_filter() {
        title.push_span(" - filter: ");
        let budget = usize::from(columns).saturating_sub(title.width() + 1);
        title.push_span(Span::styled(
            textfit::truncate_left_to_budget(&state.filter, budget),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
    }
    title
}

/// Gives the style that shows the range of `port`: yellow for a privileged port,
/// the default for a registered port, and the default, dimmed, for an ephemeral
/// port.
///
/// These are the three ranges of RFC 6335, and each port is in one of them.
///
/// The gray of an ephemeral port is not `Color::DarkGray`, because some palettes,
/// for example Solarized Dark, give that color and the background the same value.
fn port_style(port: u16) -> Style {
    match port {
        0..=1023 => Style::default().fg(Color::Yellow),
        1024..=49_151 => Style::default(),
        49_152..=u16::MAX => Style::default().add_modifier(Modifier::DIM),
    }
}

/// Tells why the table has no row, or gives `None` when it has one.
fn empty_table_message(state: &AppState) -> Option<Vec<String>> {
    if state.listeners.is_empty() {
        Some(vec![format_no_rows(state.ports)])
    } else if state.visible_listeners().next().is_none() {
        Some(vec![
            "No process name or port matches the filter".to_string(),
            "Press Esc to clear the filter".to_string(),
        ])
    } else {
        None
    }
}

/// Renders the process table, and puts the cursor after the filter while the
/// user types it.
fn render_table(frame: &mut Frame, area: Rect, state: &mut AppState) {
    // The title is between the left corner and the right corner of the border.
    let mut title = table_title(state, area.width.saturating_sub(2));
    if state.typing_filter {
        let x = u16::try_from(title.width())
            .unwrap_or(u16::MAX)
            .saturating_add(area.x + 1)
            .min(area.right().saturating_sub(1));
        frame.set_cursor_position((x, area.y));
    }
    title.push_span(" ");

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));

    if let Some(message) = empty_table_message(state) {
        let style = Style::default()
            .fg(Color::DarkGray)
            .add_modifier(Modifier::ITALIC);
        let lines: Vec<Line> = std::iter::once(Line::from(""))
            .chain(message.into_iter().map(|text| Line::styled(text, style)))
            .collect();
        let message = Paragraph::new(lines)
            .block(block)
            .alignment(ratatui::layout::Alignment::Center);

        frame.render_widget(message, area);
        return;
    }

    let header = Row::new(COLUMN_NAMES)
        .style(
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )
        .bottom_margin(1);

    let rows: Vec<Row> = state
        .visible_listeners()
        .map(|listener| {
            Row::new(vec![
                Cell::from(listener.port.number.to_string())
                    .style(port_style(listener.port.number)),
                Cell::from(listener.port.protocol.to_string()),
                Cell::from(listener.pid.as_u32().to_string()),
                Cell::from(truncate_to_width(&listener.name, 30)),
                Cell::from(format_address_cell(&listener.addresses)),
            ])
            .height(address_cell_height(listener.addresses.len()))
        })
        .collect();

    // On a narrow screen, the process name keeps 15 columns, and the address gets
    // the columns that stay. Thus no port or PID loses a digit.
    let widths = [
        Constraint::Length(5), // Port: 65535
        Constraint::Length(5), // Proto
        Constraint::Length(7), // PID: 4194304, the largest one of Linux
        Constraint::Min(15),   // Process
        Constraint::Max(ADDRESS_COLUMN_WIDTH),
    ];

    let highlight_style = Style::default()
        .bg(Color::DarkGray)
        .fg(Color::White)
        .add_modifier(Modifier::BOLD)
        .remove_modifier(Modifier::DIM);

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(highlight_style)
        .highlight_symbol(">");

    frame.render_stateful_widget(table, area, &mut state.table_state);
}

/// Renders the status bar for kill confirmations and errors.
fn render_status_bar(frame: &mut Frame, area: Rect, state: &AppState) {
    let line = match &state.kill_confirm {
        KillConfirm::None => {
            if let Some(err) = &state.refresh_error {
                Line::from(Span::styled(
                    format!(" [ERROR] {err}"),
                    Style::default().fg(Color::Red),
                ))
            } else {
                Line::from("")
            }
        }
        KillConfirm::Pending {
            pid,
            name,
            port,
            signal,
        } => {
            // The signal comes before the name, so a long name cannot push it
            // off the screen.
            let (question, color) = match signal {
                KillSignal::Term => (" Kill ".to_string(), Color::Yellow),
                KillSignal::Kill => (format!(" Force kill ({signal}) "), Color::Red),
            };
            Line::from(vec![
                Span::styled(question, Style::default().fg(color)),
                Span::styled(
                    format!("{name} (PID {pid}, {port})"),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled("? ", Style::default().fg(color)),
                Span::styled(
                    "[y/n]",
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
            ])
        }
        KillConfirm::Result { message, is_error } => {
            let color = if *is_error { Color::Red } else { Color::Green };
            Line::from(Span::styled(
                format!(" {message}"),
                Style::default().fg(color),
            ))
        }
    };

    let paragraph = Paragraph::new(line);
    frame.render_widget(paragraph, area);
}

/// One entry of the help footer: the keys, and what they do.
type KeyHint = (&'static [&'static str], &'static str);

/// Renders the help footer with keyboard shortcuts.
fn render_help_footer(frame: &mut Frame, area: Rect, state: &AppState) {
    let hints: &[KeyHint] = match &state.kill_confirm {
        KillConfirm::Pending { .. } => &[(&["y"], "confirm"), (&["n", "Esc"], "cancel")],
        _ if state.typing_filter => &[
            (&["Enter"], "keep filter"),
            (&["Esc"], "clear filter"),
            (&["Up/Down"], "navigate"),
        ],
        // Esc clears a kept filter first. This list has no space for the key /
        // in 80 columns.
        _ if state.has_filter() => &[
            (&["Up/Down"], "navigate"),
            (&["d/Enter"], "kill"),
            (&["D"], "force kill"),
            (&["r"], "refresh"),
            (&["Esc"], "clear"),
            (&["q"], "quit"),
        ],
        _ => &[
            (&["Up/Down"], "navigate"),
            (&["d/Enter"], "kill"),
            (&["D"], "force kill"),
            (&["r"], "refresh"),
            (&["/"], "filter"),
            (&["q", "Esc"], "quit"),
        ],
    };

    frame.render_widget(Paragraph::new(help_line(hints)), area);
}

/// Formats the entries of the help footer as one line, for example
/// ` r refresh  q/Esc quit`. The keys are white, and the other text is gray.
fn help_line(hints: &[KeyHint]) -> Line<'static> {
    let gray = Style::default().fg(Color::DarkGray);
    let white = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);

    let mut spans = Vec::new();
    for (index, (keys, action)) in hints.iter().enumerate() {
        spans.push(Span::styled(if index == 0 { " " } else { "  " }, gray));
        for (index, key) in keys.iter().enumerate() {
            if index > 0 {
                spans.push(Span::styled("/", gray));
            }
            spans.push(Span::styled(*key, white));
        }
        spans.push(Span::styled(format!(" {action}"), gray));
    }
    Line::from(spans)
}

/// Renders the address column content for a `ListeningProcess`.
///
/// For a single address, returns the address directly.
/// For multiple addresses, returns a multi-line tree with "Multiple" on the
/// first line and each address on its own line prefixed by tree characters
/// (`├` for middle entries, `└` for the last).
fn format_address_cell(addresses: &[String]) -> String {
    if addresses.len() <= 1 {
        return addresses.first().cloned().unwrap_or_default();
    }

    let mut out = String::from("Multiple");
    let last_idx = addresses.len() - 1;
    for (i, addr) in addresses.iter().enumerate() {
        let prefix = if i == last_idx { "└" } else { "├" };
        out.push('\n');
        out.push_str(prefix);
        out.push(' ');
        out.push_str(addr);
    }
    out
}

/// Returns the Ratatui row height needed to render a cell produced by
/// [`format_address_cell`] with `address_count` addresses.
fn address_cell_height(address_count: usize) -> u16 {
    if address_count <= 1 {
        1
    } else {
        // header "Multiple" + one row per address
        u16::try_from(address_count + 1).unwrap_or(u16::MAX)
    }
}

/// Minimum width for truncation (ellipsis + at least 1 char).
const MIN_TRUNCATION_WIDTH: usize = 4;

/// Truncates a string to fit within a maximum display width.
///
/// Uses Unicode display width to correctly handle CJK and emoji characters.
/// If truncation is needed, appends "..." and ensures the result fits.
///
/// # Panics (debug builds only)
///
/// Debug-asserts that `max_width >= MIN_TRUNCATION_WIDTH`.
fn truncate_to_width(name: &str, max_width: usize) -> String {
    debug_assert!(
        max_width >= MIN_TRUNCATION_WIDTH,
        "truncate_to_width requires max_width >= {MIN_TRUNCATION_WIDTH}, got {max_width}"
    );

    let current_width = unicode_width::UnicodeWidthStr::width(name);
    if current_width <= max_width {
        return name.to_string();
    }

    let ellipsis = "...";
    let ellipsis_width = unicode_width::UnicodeWidthStr::width(ellipsis);
    let target_width = max_width.saturating_sub(ellipsis_width);

    let mut result = String::new();
    let mut width = 0;

    for c in name.chars() {
        let char_width = UnicodeWidthChar::width(c).unwrap_or(0);
        if width + char_width > target_width {
            break;
        }
        result.push(c);
        width += char_width;
    }

    result.push_str(ellipsis);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_address_cell_single() {
        let cell = format_address_cell(&["0.0.0.0".to_string()]);
        assert_eq!(cell, "0.0.0.0");
    }

    #[test]
    fn test_format_address_cell_multiple_uses_tree() {
        let cell = format_address_cell(&[
            "0.0.0.0".to_string(),
            "127.0.0.1".to_string(),
            "::".to_string(),
        ]);
        let lines: Vec<&str> = cell.split('\n').collect();
        assert_eq!(lines.len(), 4, "expected 1 header line + 3 address lines");
        assert_eq!(lines[0], "Multiple");
        assert_eq!(lines[1], "├ 0.0.0.0");
        assert_eq!(lines[2], "├ 127.0.0.1");
        assert_eq!(lines[3], "└ ::");
    }

    #[test]
    fn test_format_address_cell_two_addresses() {
        let cell = format_address_cell(&["0.0.0.0".to_string(), "::".to_string()]);
        let lines: Vec<&str> = cell.split('\n').collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "Multiple");
        assert_eq!(lines[1], "├ 0.0.0.0");
        assert_eq!(lines[2], "└ ::");
    }

    #[test]
    fn test_address_cell_height_single() {
        assert_eq!(address_cell_height(1), 1);
    }

    #[test]
    fn test_address_cell_height_multiple() {
        // header row + one line per address
        assert_eq!(address_cell_height(2), 3);
        assert_eq!(address_cell_height(3), 4);
        assert_eq!(address_cell_height(5), 6);
    }

    #[test]
    fn test_truncate_to_width_short() {
        assert_eq!(truncate_to_width("short", 10), "short");
    }

    #[test]
    fn test_truncate_to_width_exact() {
        assert_eq!(truncate_to_width("exactly10!", 10), "exactly10!");
    }

    #[test]
    fn test_truncate_to_width_long() {
        let result = truncate_to_width("this is a very long name", 10);
        assert!(unicode_width::UnicodeWidthStr::width(result.as_str()) <= 10);
        assert!(result.ends_with("..."));
    }

    #[test]
    fn test_truncate_to_width_cjk() {
        // CJK characters are 2 columns wide each
        assert_eq!(truncate_to_width("日本語", 10), "日本語");

        // "日本語プロセス" = 14 cols, truncate to 10
        let result = truncate_to_width("日本語プロセス", 10);
        assert!(unicode_width::UnicodeWidthStr::width(result.as_str()) <= 10);
        assert!(result.ends_with("..."));
        assert_eq!(result, "日本語...");
    }

    #[test]
    fn test_truncate_to_width_emoji() {
        // Each of these emoji is 2 columns wide.
        assert_eq!(truncate_to_width("🎉🎊🎁🎈🎂", 10), "🎉🎊🎁🎈🎂");

        // 12 columns cut to 8: 5 columns for the text, then "...". The third
        // emoji would need columns 5 and 6, so the cut falls after the second.
        let result = truncate_to_width("🎉🎊🎁🎈🎂🎉", 8);
        assert!(unicode_width::UnicodeWidthStr::width(result.as_str()) <= 8);
        assert_eq!(result, "🎉🎊...");
    }

    #[test]
    fn test_truncate_to_width_accented() {
        assert_eq!(truncate_to_width("café", 10), "café");
        // "café au lait" is 12 columns; with max 8, keep 5 columns + "...".
        assert_eq!(truncate_to_width("café au lait", 8), "café ...");
    }

    #[test]
    fn test_truncate_to_width_at_minimum() {
        let result = truncate_to_width("abcdef", 4);
        assert!(unicode_width::UnicodeWidthStr::width(result.as_str()) <= 4);
        assert_eq!(result, "a...");
    }

    #[test]
    fn test_app_state_new_empty() {
        let state = AppState::new(vec![]);
        assert!(state.listeners.is_empty());
        assert!(state.table_state.selected().is_none());
    }

    #[test]
    fn test_app_state_new_with_items() {
        let listeners = vec![ListeningProcess {
            pid: Pid::try_from(1234_u32).unwrap(),
            name: "test".to_string(),
            port: Port::tcp(8080),
            addresses: vec!["0.0.0.0".to_string()],
        }];
        let state = AppState::new(listeners);
        assert_eq!(state.table_state.selected(), Some(0));
    }

    #[test]
    fn test_select_next_wraps() {
        let listeners = vec![
            ListeningProcess {
                pid: Pid::try_from(1_u32).unwrap(),
                name: "a".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(2_u32).unwrap(),
                name: "b".to_string(),
                port: Port::tcp(443),
                addresses: vec!["0.0.0.0".to_string()],
            },
        ];
        let mut state = AppState::new(listeners);
        assert_eq!(state.table_state.selected(), Some(0));
        state.select_next();
        assert_eq!(state.table_state.selected(), Some(1));
        state.select_next();
        assert_eq!(state.table_state.selected(), Some(0)); // wraps
    }

    #[test]
    fn test_select_previous_wraps() {
        let listeners = vec![
            ListeningProcess {
                pid: Pid::try_from(1_u32).unwrap(),
                name: "a".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(2_u32).unwrap(),
                name: "b".to_string(),
                port: Port::tcp(443),
                addresses: vec!["0.0.0.0".to_string()],
            },
        ];
        let mut state = AppState::new(listeners);
        assert_eq!(state.table_state.selected(), Some(0));
        state.select_previous();
        assert_eq!(state.table_state.selected(), Some(1)); // wraps
    }

    #[test]
    fn test_select_on_empty_is_noop() {
        let mut state = AppState::new(vec![]);
        state.select_next();
        assert!(state.table_state.selected().is_none());
        state.select_previous();
        assert!(state.table_state.selected().is_none());
    }

    fn row(pid: u32, port: u16) -> ListeningProcess {
        ListeningProcess {
            pid: Pid::try_from(pid).unwrap(),
            name: format!("proc-{pid}"),
            port: Port::tcp(port),
            addresses: vec!["0.0.0.0".to_string()],
        }
    }

    /// A state whose dialog asks to send `signal` to `row(100, 8080)`.
    fn pending(signal: KillSignal) -> AppState {
        let mut state = AppState::new(vec![row(100, 8080)]);
        state.ask_to_kill(signal);
        state
    }

    /// The size of the screen that [`draw`] uses.
    const COLUMNS: u16 = 80;
    const ROWS: u16 = 10;

    /// The last two lines of the screen.
    const STATUS_BAR: u16 = ROWS - 2;
    const HELP_FOOTER: u16 = ROWS - 1;

    /// Draws `state` on a screen of 80 columns.
    fn draw(state: &mut AppState) -> ratatui::buffer::Buffer {
        let backend = ratatui::backend::TestBackend::new(COLUMNS, ROWS);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, state)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// The text of the status bar and of the help footer.
    fn bottom_lines(state: &mut AppState) -> [String; 2] {
        let buffer = draw(state);
        [STATUS_BAR, HELP_FOOTER].map(|y| {
            let line: String = (0..COLUMNS).map(|x| buffer[(x, y)].symbol()).collect();
            line.trim_end().to_string()
        })
    }

    /// The colors of the text of the status bar, from left to right, with one
    /// entry for each change of the color.
    fn status_bar_colors(state: &mut AppState) -> Vec<Color> {
        let buffer = draw(state);
        let mut colors: Vec<Color> = (0..COLUMNS)
            .map(|x| &buffer[(x, STATUS_BAR)])
            .filter(|cell| cell.symbol() != " ")
            .map(|cell| cell.fg)
            .collect();
        colors.dedup();
        colors
    }

    /// The first and the last port of each range, with the color and the modifier
    /// of the range.
    const PORT_STYLES: [(u16, Color, Modifier); 6] = [
        (1, Color::Yellow, Modifier::empty()),
        (1023, Color::Yellow, Modifier::empty()),
        (1024, Color::Reset, Modifier::empty()),
        (49_151, Color::Reset, Modifier::empty()),
        (49_152, Color::Reset, Modifier::DIM),
        (65_535, Color::Reset, Modifier::DIM),
    ];

    /// The text, the colors, and the modifier of the row of `port` in the table,
    /// with one entry for each word. When `selected` is `false`, a different row
    /// has the selection.
    fn words_of_the_row(port: u16, selected: bool) -> Vec<(String, Color, Color, Modifier)> {
        const PID: u32 = 4321;
        let mut state = AppState::new(vec![row(1, 2000), row(PID, port)]);
        if selected {
            state.select_next();
        }
        let buffer = draw(&mut state);
        let name = format!("proc-{PID}");
        let y = (0..ROWS)
            .find(|y| {
                let line: String = (0..COLUMNS).map(|x| buffer[(x, *y)].symbol()).collect();
                line.contains(&name)
            })
            .expect("the table shows the row");

        // The first and the last column hold the border.
        let cells: Vec<_> = (1..COLUMNS - 1).map(|x| buffer[(x, y)].clone()).collect();
        cells
            .chunk_by(|a, b| {
                (a.symbol() == " ", a.fg, a.bg, a.modifier)
                    == (b.symbol() == " ", b.fg, b.bg, b.modifier)
            })
            .filter(|word| word[0].symbol() != " ")
            .map(|word| {
                let text = word.iter().map(ratatui::buffer::Cell::symbol).collect();
                (text, word[0].fg, word[0].bg, word[0].modifier)
            })
            .collect()
    }

    #[test]
    fn test_the_color_of_a_port_shows_its_range() {
        for (port, color, modifier) in PORT_STYLES {
            // Only the port has the style. The rest of the row keeps the default.
            let plain = |text: &str| {
                (
                    text.to_string(),
                    Color::Reset,
                    Color::Reset,
                    Modifier::empty(),
                )
            };
            assert_eq!(
                words_of_the_row(port, false),
                [
                    (port.to_string(), color, Color::Reset, modifier),
                    plain("TCP"),
                    plain("4321"),
                    plain("proc-4321"),
                    plain("0.0.0.0"),
                ],
                "port {port}"
            );
        }
    }

    #[test]
    fn test_the_selected_row_is_white_on_gray_for_each_range() {
        // A dimmed port on the gray background of the selection is hard to read.
        for (port, _, _) in PORT_STYLES {
            for (text, fg, bg, modifier) in words_of_the_row(port, true) {
                assert_eq!(
                    (fg, bg, modifier),
                    (Color::White, Color::DarkGray, Modifier::BOLD),
                    "{text} in the row of port {port}"
                );
            }
        }
    }

    /// The words of each line of the table on a screen of `columns` columns, with
    /// no border, no selection marker, and no empty line.
    fn table_words(columns: u16, listeners: Vec<ListeningProcess>) -> Vec<Vec<String>> {
        let backend = ratatui::backend::TestBackend::new(columns, ROWS);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let mut state = AppState::new(listeners);
        terminal.draw(|frame| render(frame, &mut state)).unwrap();
        let buffer = terminal.backend().buffer();
        // The border of the table takes the first line and the line above the
        // status bar.
        (1..STATUS_BAR - 1)
            .map(|y| {
                let line: String = (1..columns - 1).map(|x| buffer[(x, y)].symbol()).collect();
                line.trim_start_matches('>')
                    .split_whitespace()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|words| !words.is_empty())
            .collect()
    }

    #[test]
    fn test_the_table_shows_the_protocol_of_each_port() {
        let mut udp = row(100, 53);
        udp.port = Port::udp(53);
        assert_eq!(
            table_words(COLUMNS, vec![row(100, 53), udp]),
            [
                ["Port", "Proto", "PID", "Process", "Address"],
                ["53", "TCP", "100", "proc-100", "0.0.0.0"],
                ["53", "UDP", "100", "proc-100", "0.0.0.0"],
            ]
        );
    }

    /// A listener with the longest port, the longest PID of Linux, the longest
    /// process name of Linux (15 characters), and the `addresses`.
    fn longest_listener(addresses: &[&str]) -> ListeningProcess {
        ListeningProcess {
            pid: Pid::try_from(4_194_304_u32).unwrap(),
            name: "systemd-resolve".to_string(),
            port: Port::udp(65_535),
            addresses: addresses.iter().map(ToString::to_string).collect(),
        }
    }

    /// The words of the row of [`longest_listener`] with a full IPv6 address, on a
    /// screen of `columns` columns.
    fn longest_row(columns: u16) -> Vec<String> {
        table_words(columns, vec![longest_listener(&[LONG_ADDRESS])]).swap_remove(1)
    }

    /// An IPv6 address of 39 characters, which a UDP client often has.
    const LONG_ADDRESS: &str = "2001:1db8:1111:2222:3333:4444:5555:6666";

    #[test]
    fn test_no_column_loses_text_in_80_columns() {
        assert_eq!(
            longest_row(COLUMNS),
            ["65535", "UDP", "4194304", "systemd-resolve", LONG_ADDRESS]
        );
    }

    /// A cut IPv6 address reads as a different, valid address. A tree line also
    /// holds its prefix, thus it needs more columns than a row with one address.
    #[test]
    fn test_a_full_ipv6_address_of_a_tree_fits_in_80_columns() {
        let listener = longest_listener(&["0.0.0.0", LONG_ADDRESS]);
        let lines = table_words(COLUMNS, vec![listener]);
        // The header and the row line come before the line of each address.
        let addresses: Vec<&str> = lines[2..]
            .iter()
            .filter_map(|words| words.last().map(String::as_str))
            .collect();
        assert_eq!(addresses, ["0.0.0.0", LONG_ADDRESS]);
    }

    /// A port with a lost digit is a different port. Thus only the address and the
    /// end of a name of more than 15 columns lose text.
    #[test]
    fn test_a_narrow_screen_keeps_the_port_the_pid_and_15_columns_of_the_name() {
        let mut listener = longest_listener(&[LONG_ADDRESS]);
        listener.name = "systemd-resolve-long".to_string();
        let row = |columns| table_words(columns, vec![listener.clone()]).swap_remove(1);
        for columns in 45..=COLUMNS {
            let row = row(columns);
            assert_eq!(
                row[..4],
                ["65535", "UDP", "4194304", "systemd-resolve"],
                "{columns} columns"
            );
            assert!(LONG_ADDRESS.starts_with(&row[4]), "{columns}: {}", row[4]);
        }
        // The name has 20 columns, thus it is whole on a screen with 5 more.
        assert_eq!(row(COLUMNS + 5)[3..], [&listener.name, LONG_ADDRESS]);
    }

    #[test]
    fn test_the_dialog_of_a_force_kill_says_that_it_is_one() {
        let [term, _] = bottom_lines(&mut pending(KillSignal::Term));
        assert_eq!(term, " Kill proc-100 (PID 100, TCP port 8080)? [y/n]");

        let [kill, _] = bottom_lines(&mut pending(KillSignal::Kill));
        assert_eq!(
            kill,
            " Force kill (SIGKILL) proc-100 (PID 100, TCP port 8080)? [y/n]"
        );
    }

    #[test]
    fn test_the_dialog_names_the_udp_port_of_the_selected_row() {
        let mut udp = row(100, 53);
        udp.port = Port::udp(53);
        let mut state = AppState::new(vec![udp]);
        state.ask_to_kill(KillSignal::Term);
        let [question, _] = bottom_lines(&mut state);
        assert_eq!(question, " Kill proc-100 (PID 100, UDP port 53)? [y/n]");
    }

    #[test]
    fn test_only_the_dialog_of_a_force_kill_is_red() {
        // The name of the process is white between the question and `[y/n]`.
        for (signal, color) in [
            (KillSignal::Term, Color::Yellow),
            (KillSignal::Kill, Color::Red),
        ] {
            assert_eq!(
                status_bar_colors(&mut pending(signal)),
                [color, Color::White, color],
                "{signal}"
            );
        }
    }

    #[test]
    fn test_the_footer_shows_the_force_kill_key_in_80_columns() {
        let [_, footer] = bottom_lines(&mut AppState::new(vec![row(100, 8080)]));
        assert_eq!(
            footer,
            " Up/Down navigate  d/Enter kill  D force kill  r refresh  / filter  q/Esc quit"
        );
    }

    #[test]
    fn test_the_footer_of_the_dialog_shows_its_keys() {
        let [_, footer] = bottom_lines(&mut pending(KillSignal::Term));
        assert_eq!(footer, " y confirm  n/Esc cancel");
    }

    #[test]
    fn test_only_the_keys_of_the_footer_are_white() {
        let buffer = draw(&mut AppState::new(vec![row(100, 8080)]));
        let white: String = (0..COLUMNS)
            .map(|x| &buffer[(x, HELP_FOOTER)])
            .filter(|cell| cell.fg == Color::White)
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert_eq!(white, "Up/Downd/EnterDr/qEsc");
    }

    fn result_of(state: &AppState) -> (String, bool) {
        match &state.kill_confirm {
            KillConfirm::Result { message, is_error } => (message.clone(), *is_error),
            other => panic!("expected a result, got {other:?}"),
        }
    }

    #[test]
    fn test_confirm_kill_sends_nothing_when_the_process_exited() {
        let mut state = pending(KillSignal::Term);
        let called = std::cell::Cell::new(false);
        let sent = state.confirm_kill(vec![row(200, 3000)], |_, _| {
            called.set(true);
            Ok(())
        });
        assert!(!sent);
        assert!(
            !called.get(),
            "the PID can belong to a different process now"
        );
        let (message, is_error) = result_of(&state);
        assert!(is_error);
        assert!(message.contains("no longer listens"), "{message}");
    }

    #[test]
    fn test_confirm_kill_sends_nothing_when_the_pid_has_a_new_owner() {
        let mut state = pending(KillSignal::Term);
        let mut reused = row(100, 8080);
        reused.name = "other-program".to_string();
        let called = std::cell::Cell::new(false);
        let sent = state.confirm_kill(vec![reused], |_, _| {
            called.set(true);
            Ok(())
        });
        assert!(!sent);
        assert!(!called.get());
    }

    /// One process can have the TCP port and the UDP port of one number. The
    /// dialog is about one of the two rows, and only that row counts.
    #[test]
    fn test_confirm_kill_sends_nothing_when_only_the_other_protocol_stays() {
        let mut state = pending(KillSignal::Term);
        let mut only_udp = row(100, 8080);
        only_udp.port = Port::udp(8080);
        let called = std::cell::Cell::new(false);
        let sent = state.confirm_kill(vec![only_udp], |_, _| {
            called.set(true);
            Ok(())
        });
        assert!(!sent);
        assert!(!called.get());
    }

    #[test]
    fn test_confirm_kill_sends_the_signal_when_the_row_is_still_there() {
        let mut state = pending(KillSignal::Term);
        let target = Pid::try_from(100_u32).unwrap();
        let called_with = std::cell::Cell::new(None);
        let sent = state.confirm_kill(vec![row(100, 8080)], |pid, signal| {
            called_with.set(Some((pid, signal)));
            Ok(())
        });
        assert!(sent);
        assert_eq!(called_with.get(), Some((target, KillSignal::Term)));
        let (message, is_error) = result_of(&state);
        assert!(!is_error);
        assert_eq!(message, "Sent SIGTERM to proc-100 (PID 100)");
    }

    #[test]
    fn test_confirm_kill_names_sigkill_in_its_result() {
        let mut state = pending(KillSignal::Kill);
        assert!(state.confirm_kill(vec![row(100, 8080)], |_, _| Ok(())));
        assert_eq!(
            result_of(&state),
            ("Sent SIGKILL to proc-100 (PID 100)".to_string(), false)
        );
    }

    #[test]
    fn test_refresh_keeps_the_second_port_of_one_pid() {
        // One process that listens on two ports has two rows.
        let rows = vec![row(100, 80), row(100, 443)];
        let mut state = AppState::new(rows.clone());
        state.select_next();
        assert_eq!(state.selected_listener().unwrap().port, Port::tcp(443));

        state.refresh(rows);
        assert_eq!(state.table_state.selected(), Some(1));
        assert_eq!(state.selected_listener().unwrap().port, Port::tcp(443));
    }

    #[test]
    fn test_refresh_keeps_the_udp_port_of_a_process_with_both_protocols() {
        // A DNS server has TCP port 53 and UDP port 53, thus two rows.
        let mut udp = row(100, 53);
        udp.port = Port::udp(53);
        let rows = vec![row(100, 53), udp];
        let mut state = AppState::new(rows.clone());
        state.select_next();

        state.refresh(rows);
        assert_eq!(state.selected_listener().unwrap().port, Port::udp(53));
    }

    #[test]
    fn test_refresh_moves_to_the_nearest_row_when_the_selected_row_is_gone() {
        let mut state = AppState::new(vec![row(1, 80), row(2, 443), row(3, 8080)]);
        state.select_next(); // row(2, 443)

        state.refresh(vec![row(1, 80), row(3, 8080)]);
        assert_eq!(state.table_state.selected(), Some(1));
    }

    #[test]
    fn test_refresh_clamps_when_the_last_row_is_gone() {
        let mut state = AppState::new(vec![row(1, 80), row(2, 443), row(3, 8080)]);
        state.select_previous(); // wraps to row(3, 8080)

        state.refresh(vec![row(1, 80), row(2, 443)]);
        assert_eq!(state.table_state.selected(), Some(1));
    }

    #[test]
    fn test_refresh_preserves_selection_by_pid() {
        let listeners = vec![
            ListeningProcess {
                pid: Pid::try_from(100_u32).unwrap(),
                name: "nginx".to_string(),
                port: Port::tcp(80),
                addresses: vec!["0.0.0.0".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(200_u32).unwrap(),
                name: "node".to_string(),
                port: Port::tcp(3000),
                addresses: vec!["127.0.0.1".to_string()],
            },
        ];
        let mut state = AppState::new(listeners);
        state.select_next(); // select PID 200
        assert_eq!(
            state.selected_listener().unwrap().pid,
            Pid::try_from(200_u32).unwrap()
        );

        // Refresh with new list where PID 200 is now first (new process added before it)
        let new_listeners = vec![
            ListeningProcess {
                pid: Pid::try_from(50_u32).unwrap(),
                name: "redis".to_string(),
                port: Port::tcp(6379),
                addresses: vec!["127.0.0.1".to_string()],
            },
            ListeningProcess {
                pid: Pid::try_from(200_u32).unwrap(),
                name: "node".to_string(),
                port: Port::tcp(3000),
                addresses: vec!["127.0.0.1".to_string()],
            },
        ];
        state.refresh(new_listeners);
        assert_eq!(
            state.selected_listener().unwrap().pid,
            Pid::try_from(200_u32).unwrap()
        );
        assert_eq!(state.table_state.selected(), Some(1));
    }
}
