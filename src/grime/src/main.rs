//! `grime` - Git ReadIness for Merging Externally: would merging a branch into
//! HEAD conflict, and by how much?

use std::process::ExitCode;

use anyhow::{Context, Result};
use buildinfo::version_string;
use clap::Parser;
use gitscratch::{Capture, Conflicts, Console, Measurement, Operation, Report};
use termbar::TerminalWidth;

/// The tool's own name, on every line it prints and on the report it renders.
///
/// One constant rather than a literal per call site, so the prefix a script
/// greps for and the prefix [`Report`] indents its summary under cannot end up
/// disagreeing.
const TOOL: &str = "grime";

/// The operation that this tool replays, and so the words of each line about it.
const OPERATION: Operation<'static> = Operation::Merge;

// No `about` in the attribute below, and the absence is the point. clap's
// derive takes the doc comment as the help text. A bare `about` takes
// `CARGO_PKG_DESCRIPTION` instead, and the doc comment then reaches nobody.
// Two sentences describe the tool, one of them is dead, and the dead one sits
// where a developer edits the help. The manifest keeps its own sentence, which
// crates.io and `cargo search` show to a reader who has run nothing.
//
// One line only. A second paragraph here becomes clap's `long_about`, which
// `--help` prints and `-h` does not, and the two spellings of one switch then
// answer differently.
/// Report whether merging BRANCH into HEAD would conflict, and by how much
#[derive(Parser, Debug)]
#[clap(author, version = version_string!())]
struct Args {
    /// Branch to merge into HEAD [default: main, else master]
    ///
    // The default is stated in the doc comment above rather than through clap's
    // `default_value`, and the difference is the refusal. A `default_value` of
    // `main` hands the tool a name in a repository that has no `main`, and the
    // run then fails as though the developer had typed a branch that does not
    // exist. The choice needs to see the repository, so it happens where the
    // repository is open - and `None` is how it learns nobody named one.
    #[clap(value_name = "BRANCH")]
    branch: Option<String>,

    /// Print nothing about the merge - the exit code is the answer
    #[clap(short, long)]
    quiet: bool,

    /// Print the diff of the one halt of the merge after the breakdown
    ///
    // A request for the diff and a request for no output contradict each
    // other, so clap refuses the pair with its usage error and exit 2. A tool
    // that obeys one of the two in silence surprises the caller who gave the
    // other.
    #[clap(long, conflicts_with = "quiet")]
    diff: bool,
}

/// Hands the whole shell to [`Console::answer`] - what this tool says, the one
/// switch that silences it, and the three exit codes it answers with. The
/// question below is all that is left, and it is all `grime` owns.
///
/// A run that names no `BRANCH` is not a usage error. The argument is
/// optional, and the branch it stands for is chosen from the repository - so a
/// repository that holds no default branch to pick is refused by `grime`
/// itself, in a message `-q` does silence.
///
/// See [`Console::answer`] for why an [`ExitCode`] is returned rather than a
/// `Result`: a `Result` exits **1**, which is already the code for a merge that
/// would conflict.
fn main() -> ExitCode {
    let args = Args::parse();

    decide_color();

    Console::answer(TOOL, args.quiet, |console| run(&args, console))
}

/// Decide once, before the first word, whether the halt diff of `--diff` is in
/// color.
///
/// Only the halt diff is painted. `gitscratch` paints it with `colored`, and
/// `colored` decides at format time whether to write the codes of its paint.
/// Its own rules cover a terminal and the usual variables.
///
/// [`termwindow::should_force_colors_here`] adds the rule of a wrapper, which
/// `colored` cannot see: a pipe, and a width stated in `COLUMNS`, as
/// `viddy(1)` gives. It also holds the two variables that refuse that rule,
/// `NO_COLOR` and `CLICOLOR=0`, and the parse of `COLUMNS` that `termbar`
/// uses for the width. `grind` asks the same function, so the two tools paint
/// by one rule, and a fix to it reaches both.
///
/// The override is `set_override(true)` or nothing. The answer never goes to
/// `set_override` directly. On a terminal that answer is false, and
/// `set_override(false)` turns off the color that `colored` gives a terminal by
/// itself.
fn decide_color() {
    if termwindow::should_force_colors_here() {
        #[expect(
            clippy::disallowed_methods,
            reason = "this process decides its own color output at startup; the ban covers the tests, which must go through testcolor::with_forced_ansi"
        )]
        colored::control::set_override(true);
    }
}

/// Answer the question, returning what the merge would cost.
///
/// # Errors
///
/// Returns an error if the current directory cannot be read, is not inside a
/// git repository, has no commit at HEAD to merge into, holds no branch the run
/// could measure against - the one named, or a default when none was named - or
/// if the merge itself failed without leaving a conflict to measure. Not for a
/// working tree that cannot be inspected: that only costs the uncommitted-work
/// note, which is a caveat rather than part of the answer.
fn run(args: &Args, console: &Console) -> Result<Conflicts> {
    let cwd = std::env::current_dir().context("could not determine the current directory")?;
    // `gitscratch` owns the questions that come before a replay, and their
    // order. `grind` and `gsw` ask them through the same call.
    let measurement = Measurement::prepare(&cwd, OPERATION, args.branch.as_deref())?;

    // The branch that the measurement chose, so this line tells the developer
    // which branch got measured on a run that named none.
    let action = OPERATION.action(measurement.branch());
    // The tool's name alone. The note below reads nothing else, and the verdict
    // adds the action on the next line. `UnwordedReport` is `Copy`, so one
    // value serves both.
    let unworded = Report::for_tool(TOOL);
    let report = unworded.describing(&action).naming_stops_of(OPERATION);

    // `--diff` asks for the capture. Without it, the merge captures nothing and
    // costs what it cost before the flag existed.
    let capture = if args.diff {
        Capture::Diffs
    } else {
        Capture::Nothing
    };
    // The display reports the three phases of the merge and no commit count,
    // because git counts no steps in a merge.
    // `Console` decides whether it shows (a terminal, no `-q`, the delay) and
    // clears it before the note and the verdict, so this call site decides
    // nothing.
    let (conflicts, diffs) =
        measurement.replay_with_progress(OPERATION, capture, console.progress(&action))?;

    // There is a verdict now, so the caveat has something to qualify. A caveat
    // ahead of a merge that failed qualifies a verdict that never arrives.
    //
    // The wait costs the reader nothing. The note goes to stderr and the
    // verdict to stdout, so the caveat still reaches a terminal ahead of the
    // sentence it qualifies. A caller who pipes stdout gets the same bytes
    // whether or not the tree was dirty.
    if let Some(note) = unworded.dirty_note(measurement.uncommitted()) {
        console.note(&note);
    }

    // The breakdown lines its hunk counts up in one column, and past the
    // right-hand edge of the terminal there is no such column: the terminal
    // wraps every one of those lines instead. So the width goes to the
    // renderer, which clamps the name column to fit and gives a name too wide
    // for the clamp a line of its own. Reading the terminal is this tool's job
    // rather than the library's, because it is a decision about this program's
    // own output and `gitscratch` renders for every consumer that asks.
    //
    // Through `TerminalWidth` rather than off the ioctl, because a terminal
    // that carries no window answers that ioctl with zero columns and succeeds.
    // A run laid out at zero columns puts every name on a line of its own for
    // no reason. `get_or_default` refuses the zero and stands the fallback of
    // 80 columns in its place.
    //
    // It also decides between the two sources of a width. A width the
    // environment states in `COLUMNS` wins, and the ioctl answers when the
    // environment states none. That is the rule POSIX gives the variable, and
    // it is what lets a wrapper report the terminal it holds and lets a test
    // state a width of its own.
    console
        .verdict(&report.render_within(&conflicts, usize::from(TerminalWidth::get_or_default())));

    // The diff comes after the verdict that it explains, on the same stream.
    // `render_diffs` gives nothing for a merge that did not halt or that
    // captured nothing, so a clean run prints the same bytes with the flag and
    // without it. A run that fails never gets here, because the merge returned
    // its error above. A diff with no answer is no part of an answer.
    //
    // The report names no stops of a merge, so the diff of the one halt comes
    // with no stop heading. A heading of `stop 1 of 1` names a constant, as the
    // stop count does.
    //
    // Through `Console::verdict` like the verdict, so `-q` reaches it and a
    // failed write costs the words and never the exit code. clap refuses `-q`
    // with `--diff`, so the reach of `-q` here is a second guard.
    if let Some(text) = report.render_diffs(&diffs) {
        console.verdict(&text);
    }

    Ok(conflicts)
}
