//! The table of `wu`: one row for each process and each file that it has open.

use crate::{ProcessInfo, UNKNOWN};

/// Gives the table of `processes`, one row for each entry in the given order.
pub(crate) fn render(processes: &[ProcessInfo]) -> String {
    let mut lines = vec![
        format!(
            "{:<8} {:<20} {:<15} {:<10} FILE",
            "PID", "NAME", "USER", "ACCESS"
        ),
        "-".repeat(80),
    ];
    for process in processes {
        let file = process
            .file_path
            .as_ref()
            .map_or_else(|| UNKNOWN.to_string(), |path| path.display().to_string());
        lines.push(format!(
            "{:<8} {:<20} {:<15} {:<10} {}",
            process.pid,
            truncate_string(&process.name, 20),
            process.user.as_deref().unwrap_or(UNKNOWN),
            process.access_mode.as_deref().unwrap_or(UNKNOWN),
            truncate_string(&file, 40)
        ));
    }
    lines.join("\n")
}

fn truncate_string(s: &str, max_len: usize) -> String {
    // Compare on character counts (not bytes) and truncate via chars().take so
    // we never slice in the middle of a multi-byte UTF-8 codepoint.
    let char_count = s.chars().count();
    if char_count <= max_len {
        s.to_string()
    } else {
        let keep = max_len.saturating_sub(3);
        let prefix: String = s.chars().take(keep).collect();
        format!("{prefix}...")
    }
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
        let table = render(&[
            process(1, "sleep", "/tmp/a"),
            process(4_194_304, "日本語テスト", "/tmp/日本語/🎉/café.txt"),
        ]);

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
}
