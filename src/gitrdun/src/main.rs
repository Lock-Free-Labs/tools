use anyhow::Result;
use clap::Parser;
use globset::Glob;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

mod cli;
mod date;
mod git;
mod lines;
mod ollama;
mod results;
mod stats;
mod ui;

use cli::Args;
use git::{get_git_user_email, ScanOptions};
use results::{format_results, write_output_file};
use ui::ProgressDisplay;

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    // Parse the start string
    let now = date::now();
    let threshold_time = date::parse_start(&args.start, &now)?;

    // Parse the end string if provided
    let end_time = if let Some(end_str) = &args.end {
        Some(date::parse_end(end_str, &now)?)
    } else {
        None
    };

    // If meta-ollama is set, enable ollama as well
    let use_ollama = args.ollama || args.meta_ollama;

    // Determine search paths
    let paths = if let Some(root) = &args.root {
        vec![root.clone()]
    } else if !args.paths.is_empty() {
        args.paths.clone()
    } else {
        // Default case: check if we're in a git repository
        let current_dir = PathBuf::from(".");
        if let Some(repo_root) = git::get_repository_root(&current_dir) {
            vec![repo_root]
        } else {
            vec![current_dir]
        }
    };

    // Get git user email
    let user_email = get_git_user_email(&stats::GitStats::new())?;

    // Create progress display
    let progress = Arc::new(ProgressDisplay::new(
        threshold_time.clone(),
        end_time.clone(),
        use_ollama,
    ));

    // Create scan options
    let scan_options = ScanOptions {
        search_all_branches: args.all,
        filter_by_user: args.filter_user,
        find_nested: args.find_nested,
        ignore_failures: args.ignore_failures,
        claude_only: args.claude,
        count_lines: args.lines,
        exclude_repos: args
            .exclude_repo
            .iter()
            .map(Glob::compile_matcher)
            .collect(),
    };

    // Run the progress UI
    let ui_handle = {
        let progress = Arc::clone(&progress);
        thread::spawn(move || {
            if io::stdout().is_terminal() {
                // Run interactive UI
                if let Err(e) = progress.run_interactive() {
                    eprintln!("UI error: {}", e);
                }
            } else {
                // Simple progress output
                while !progress.is_cancelled() && !progress.is_all_complete() {
                    progress.print_simple_progress();
                    thread::sleep(Duration::from_millis(100));
                }
                // Print final status
                if progress.is_all_complete() {
                    progress.print_simple_progress();
                }
            }
        })
    };

    let search_result = git::search(
        &paths,
        threshold_time,
        end_time,
        &user_email,
        &scan_options,
        &|dirs, repos, path| progress.update_progress(dirs, repos, path.to_string()),
        &progress.cancellation_token(),
    );

    // Signal that scanning is complete
    progress.set_scan_complete();

    // Format results (and run Ollama, if enabled) in a background task
    // while the UI is still running. `format_results` is a pure function:
    // it builds the output string but does NOT write any files.
    let format_handle = {
        let args = args.clone();
        let progress_clone = Arc::clone(&progress);
        let cancellation_token = progress.cancellation_token();

        tokio::task::spawn_blocking(move || {
            tokio::runtime::Handle::current().block_on(async move {
                format_results(
                    &search_result,
                    &args,
                    use_ollama,
                    Some(progress_clone),
                    cancellation_token,
                )
                .await
            })
        })
    };

    // Always drive the format task to completion — even on cancel — so
    // the spawn_blocking thread doesn't outlive main(). The buffer is
    // discarded if the user cancelled.
    let format_result = format_handle.await;
    if use_ollama {
        progress.set_ollama_complete();
    }

    // Wait for UI to finish
    let _ = ui_handle.join();

    // Re-sample cancellation AFTER format_handle resolves: a cancel that
    // arrives mid-formatting should also suppress the final write.
    if progress.is_cancelled() {
        return Ok(());
    }

    let buffer = match format_result {
        Ok(buffer) => buffer,
        Err(e) => {
            eprintln!("Error joining format task: {}", e);
            return Ok(());
        }
    };

    // After the TUI exits, print the captured output to stdout exactly
    // once and write it to a file exactly once. Previously this block
    // re-ran `format_results` (duplicating work and creating a second
    // timestamped output file one second later).
    print!("{}", buffer);
    let _ = io::stdout().flush();

    match write_output_file(&args, &buffer) {
        Ok(Some(path)) => println!("📝 Results written to {}", path.display()),
        Ok(None) => {}
        Err(e) => println!("⚠️  Error writing to output file: {}", e),
    }

    Ok(())
}
