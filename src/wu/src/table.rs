//! The table of `wu`: one row for each process and each file that it has open.

use comfy_table::{presets::UTF8_FULL, ColumnConstraint, ContentArrangement, Table};

use crate::{ProcessInfo, UNKNOWN};

/// The name of each column of the table, in order.
const COLUMNS: [&str; 5] = ["PID", "NAME", "USER", "ACCESS", "FILE"];

/// The place of the PID column in [`COLUMNS`].
const PID_COLUMN: usize = 0;

/// Gives the table of `processes`, one row for each entry in the given order.
///
/// Each value is complete, because a path that the table cuts opens no file.
/// `width` wraps the table at that many columns of the terminal. `None` keeps
/// each entry on one line. The PID never wraps.
pub(crate) fn render(processes: &[ProcessInfo], width: Option<u16>) -> String {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        // The caller gives the width. `comfy_table` reads the terminal through
        // `crossterm::terminal::size`, which this workspace bans: a terminal
        // that carries no window answers that call with zero columns.
        .force_no_tty()
        .set_header(COLUMNS);
    if let Some(width) = width {
        table.set_width(width);
    }
    for process in processes {
        let file = process
            .file_path
            .as_ref()
            .map_or_else(|| UNKNOWN.to_string(), |path| path.display().to_string());
        table.add_row([
            process.pid.to_string(),
            process.name.clone(),
            process.user.as_deref().unwrap_or(UNKNOWN).to_string(),
            process
                .access_mode
                .as_deref()
                .unwrap_or(UNKNOWN)
                .to_string(),
            file,
        ]);
    }
    if let Some(column) = table.column_mut(PID_COLUMN) {
        column.set_constraint(ColumnConstraint::ContentWidth);
    }
    table.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use unicode_width::UnicodeWidthStr;

    /// The access mode of each entry of these tests.
    const ACCESS: &str = "fd:3";

    /// Gives an entry for the process `pid` that has `path` open.
    fn process(pid: u32, name: &str, path: &str) -> ProcessInfo {
        ProcessInfo {
            pid,
            name: name.to_string(),
            user: Some("1000".to_string()),
            access_mode: Some(ACCESS.to_string()),
            file_descriptor: Some("3".to_string()),
            file_path: Some(PathBuf::from(path)),
        }
    }

    /// A character of a name can take two columns of the terminal. A layout
    /// that counts characters then moves each column to the right of that name.
    #[test]
    fn a_name_with_wide_characters_does_not_move_the_next_columns() {
        let processes = [
            process(1, "sleep", "/tmp/a"),
            process(4_194_304, "日本語テスト", "/tmp/日本語/🎉/café.txt"),
        ];
        let table = render(&processes, None);

        let starts: Vec<usize> = table
            .lines()
            .filter_map(|line| line.split_once(ACCESS))
            .map(|(before, _)| before.width())
            .collect();
        assert_eq!(starts.len(), 2, "one row for each process:\n{table}");
        assert_eq!(
            starts[0], starts[1],
            "the ACCESS column starts at two places:\n{table}"
        );
    }

    /// A person copies the PID into `kill`, thus the table never breaks it.
    #[test]
    fn a_narrow_table_keeps_the_pid_on_one_line() {
        let table = render(&[process(4_194_304, "sleep", "/tmp/a")], Some(30));

        assert!(table.contains("4194304"), "the PID is broken:\n{table}");
    }
}
