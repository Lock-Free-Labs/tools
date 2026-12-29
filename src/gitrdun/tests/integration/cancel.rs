//! A search stops its work when its token is cancelled.

use crate::support::{january, options, Workspace, USER};
use gitrdun::git::{self, ScanOptions, SearchResult};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio_util::sync::CancellationToken;

/// Searches all of `workspace` with this token and this progress callback.
fn search(
    workspace: &Workspace,
    options: &ScanOptions,
    on_progress: &git::ProgressCallback<'_>,
    cancel: &CancellationToken,
) -> SearchResult {
    git::search(
        &[workspace.path()],
        january(5, 0),
        None,
        USER,
        options,
        on_progress,
        cancel,
    )
}

/// Searches all of `workspace`, and cancels the search when the read of the
/// repository at `name` starts.
///
/// The scan reports the directory of the repository one time, and the read of
/// the repository reports it a second time.
fn cancel_at_the_read_of(workspace: &Workspace, name: &str, options: &ScanOptions) -> SearchResult {
    let repository = workspace.path().join(name);
    let cancel = CancellationToken::new();
    let reports = AtomicUsize::new(0);
    let result = search(
        workspace,
        options,
        &|_, _, path| {
            if Path::new(path) == repository && reports.fetch_add(1, Ordering::Relaxed) == 1 {
                cancel.cancel();
            }
        },
        &cancel,
    );
    assert!(cancel.is_cancelled(), "the search must read {name}");
    result
}

fn with_lines(count_lines: bool) -> ScanOptions {
    ScanOptions {
        count_lines,
        ..options()
    }
}

/// The count of the commits that `result` counted rows for.
fn counted_commits(result: &SearchResult) -> usize {
    result
        .lines
        .iter()
        .flatten()
        .map(|repository| repository.commits.len())
        .sum()
}

#[test]
fn a_search_that_is_cancelled_before_it_starts_does_no_work() {
    let workspace = Workspace::new();
    workspace.three_commits("a");
    let cancel = CancellationToken::new();
    cancel.cancel();

    for count_lines in [false, true] {
        let reports = AtomicUsize::new(0);
        let result = search(
            &workspace,
            &with_lines(count_lines),
            &|_, _, _| {
                reports.fetch_add(1, Ordering::Relaxed);
            },
            &cancel,
        );

        assert_eq!(reports.into_inner(), 0, "count_lines: {count_lines}");
        assert!(result.repositories.is_empty());
        assert_eq!(counted_commits(&result), 0);
    }
}

#[test]
fn a_cancel_stops_the_count_of_the_rows() {
    let workspace = Workspace::new();
    workspace.three_commits("a");

    let result = cancel_at_the_read_of(&workspace, "a", &with_lines(true));

    assert_eq!(counted_commits(&result), 0);
}

#[test]
fn a_cancel_stops_the_read_of_the_next_repository() {
    let workspace = Workspace::new();
    workspace.three_commits("a");
    workspace.three_commits("b");

    let result = cancel_at_the_read_of(&workspace, "a", &with_lines(false));

    assert!(!result
        .repositories
        .contains_key(&workspace.path().join("b")));
}
