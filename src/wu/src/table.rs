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
