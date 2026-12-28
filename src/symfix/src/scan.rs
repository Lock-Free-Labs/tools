//! The walk, and the way it tells a broken link from a working one.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::slice;

use walkdir::{DirEntry, WalkDir};

use crate::repair::{Planner, Refusal, Repair};
use crate::{line, Options, Summary};

/// What the operating system says about the target of one symbolic link.
#[derive(Debug)]
pub enum LinkState {
    /// The target resolves. The tool does nothing.
    Intact,
    /// The target is not there. This is the one state a repair acts on.
    Broken,
    /// The resolution failed, and not because the target is absent.
    ///
    /// A link with no read permission on a directory along its target, and a
    /// link that points at itself, both land here. The tool never rewrites such
    /// a link: it does not understand why the link failed, so it cannot know
    /// that a rewrite would be an improvement.
    Unresolvable(io::Error),
}

/// Whether `error` proves that nothing is at the path that gave it.
///
/// A file on the way proves that nothing is below it. [`classify`] does not use
/// this rule, because the walk never rewrites a link that goes through a file.
pub(crate) fn proves_absence(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Asks the operating system to resolve the link at `path`.
///
/// `fs::metadata` follows the link, so its answer is about the target and not
/// about the link. Only [`io::ErrorKind::NotFound`] means the target is absent;
/// every other error means the question could not be answered at all, which is
/// a different thing and gets a different state.
pub fn classify(path: &Path) -> LinkState {
    match fs::metadata(path) {
        Ok(_) => LinkState::Intact,
        Err(error) if error.kind() == io::ErrorKind::NotFound => LinkState::Broken,
        Err(error) => LinkState::Unresolvable(error),
    }
}

/// Walks the tree under `root`.
///
/// `WalkDir` does not follow links, which is what this tool needs: a link is
/// the thing to examine, and a walk that followed one would examine the tree
/// behind it instead. The walk is not sorted, thus the order of the report
/// follows the order the directories come back in.
///
/// [`Options::skip`] names the directories the walk does not enter, and
/// [`skipped`] says which entries those are.
///
/// The walk calls `walkdir` and not the `filewalker` crate of this workspace,
/// for three reasons. `FileWalker::new` takes a `Vec<String>`, so a directory
/// whose name is not UTF-8 cannot be named, and this tool carries every path as
/// a `PathBuf` or an `OsString` on purpose. `FileWalker` has no skip: its
/// filter matches a name, and `walk` applies that filter to an entry the walk
/// already entered, though a skip must stop the descent. Last, `walk` writes
/// its warnings with `eprintln!`, straight to the standard error of the
/// process, and this tool writes every line through the two writers the caller
/// gives it, which is what lets a test read the whole report back.
pub(crate) fn walk<'a>(
    root: &Path,
    options: &'a Options,
) -> impl Iterator<Item = walkdir::Result<DirEntry>> + 'a {
    // `filter_entry` is what makes `--skip` a skip and not a filter: an entry
    // it refuses is never descended into, so the walk of a project never enters
    // `node_modules` at all rather than walking it and dropping what it found.
    //
    // The predicate stays pure and writes nothing, though a `Skipping
    // directory:` line under `--verbose` would be welcome. `filter_entry` holds
    // the closure for the whole walk, so a closure that wrote to `err` would
    // hold `err` borrowed across every iteration of the loop of the caller, which
    // also writes to it. A debug line is not worth a second writer, a cell, or a
    // buffer of paths to be flushed after the walk.
    WalkDir::new(root)
        .into_iter()
        .filter_entry(|entry| !skipped(options, entry))
}

/// Reports every broken link under `options.root`, and repairs the ones that the
/// options let it repair.
pub(crate) fn scan(
    options: &Options,
    out: &mut dyn Write,
    err: &mut dyn Write,
    summary: &mut Summary,
) {
    let mut planner = Planner::new(options);

    for entry in walk(&options.root, options) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                report_walk_error(err, &error);
                continue;
            }
        };

        // `file_type` here describes the entry itself, because the walk does
        // not follow links. A link that points at a directory is thus a link,
        // and not a directory to descend into.
        if !entry.file_type().is_symlink() {
            continue;
        }

        let path = entry.path();
        if options.verbose {
            line(err, format_args!("Found symlink: {}", path.display()));
        }

        // This match is the whole gate a repair sits behind. A repair belongs
        // in `report_broken` and nowhere else, so a link the tool could not
        // resolve reaches no repair at all — not by a check inside the repair,
        // which a later change could forget, but because the two states never
        // meet the same code.
        //
        // The planner answers, because a dry run must also find a link that
        // an earlier repair makes work.
        match planner.classify(path) {
            LinkState::Intact => {}
            LinkState::Unresolvable(error) => report_unresolvable(path, &error, err, summary),
            LinkState::Broken => report_broken(options, &mut planner, path, out, err, summary),
        }
    }
}

/// Reads the target of the link at `path`, and writes the warning line when
/// that read fails.
///
/// A link is read only once the tool has something to say about it, so a tree
/// of working links costs one system call for each link and no more.
///
/// A link whose target cannot be read counts in nothing at all. Both of the
/// lines this module writes name the target, neither one can name a target it
/// could not read, and a count with no line under it is a number a reader
/// cannot act on.
fn read_target(path: &Path, err: &mut dyn Write) -> Option<PathBuf> {
    match fs::read_link(path) {
        Ok(target) => Some(target),
        Err(error) => {
            line(
                err,
                format_args!(
                    "Warning: cannot read the symlink {}: {error}",
                    path.display()
                ),
            );
            None
        }
    }
}

/// Reports one broken link, counts it, and repairs it when the options give
/// the tool a way to.
///
/// This is where the repair sits. The link that reaches this function is the
/// one link the operating system says is absent, which is the one state a
/// rewrite can improve, and its target is already in hand.
///
/// The report names the broken link before the repair runs, thus a reader sees
/// every link the tool found even when a repair fails, and a run that repairs
/// everything still says what was wrong.
///
/// A repair that fails writes its warning to the error stream and counts in
/// [`Summary::unfixable`]. The link is still broken, and a count of repairs that
/// included the ones that did not happen would be a number a reader cannot act
/// on.
///
/// A run under [`Options::dry_run`] reports the repair as a plan and counts it
/// in [`Summary::fixed`]. [`Planner::carry_out`] then leaves the link alone.
fn report_broken(
    options: &Options,
    planner: &mut Planner<'_>,
    path: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
    summary: &mut Summary,
) {
    let Some(target) = read_target(path, err) else {
        return;
    };

    line(
        out,
        format_args!("Broken symlink: {} -> {}", path.display(), target.display()),
    );
    summary.broken += 1;

    let plan = match planner.plan(path, target.as_os_str(), err) {
        None => return,
        Some(Ok(plan)) => plan,
        Some(Err(refusal)) => {
            report_refusal(out, path, &target, &refusal);
            if matches!(refusal, Refusal::Outside) {
                summary.outside += 1;
            } else {
                summary.unfixable += 1;
            }
            return;
        }
    };

    // Everything above this point only read the tree. `Planner::carry_out` is
    // the one call that can change it, and it writes nothing in a dry run.
    match planner.carry_out(&plan) {
        Ok(()) => {
            let opening = if options.dry_run {
                "Would fix"
            } else {
                "Fixed"
            };
            report_repair(out, opening, &plan);
            summary.fixed += 1;
        }
        Err(error) => {
            line(
                err,
                format_args!("Warning: cannot replace {}: {error}", path.display()),
            );
            summary.unfixable += 1;
        }
    }
}

/// Writes the line that says why the link at `link`, which holds `target`, gets
/// no repair.
///
/// A text edit gives no such line. Its debug lines name each target that it
/// built, and the closing lines hold the count.
fn report_refusal(out: &mut dyn Write, link: &Path, target: &Path, refusal: &Refusal) {
    let (reason, shown, candidates): (String, &Path, &[PathBuf]) = match refusal {
        Refusal::NoEdit => return,
        Refusal::Outside => (
            "Left alone, the target is not under --from".into(),
            target,
            &[],
        ),
        Refusal::Missing(new_target) => (
            "Cannot fix, the new target does not exist".into(),
            Path::new(new_target),
            &[],
        ),
        Refusal::Unreadable(new_target, error) => (
            format!(
                "Cannot fix, symfix cannot read the new target ({error}). Remove the cause, then \
                 run symfix again"
            ),
            Path::new(new_target),
            &[],
        ),
        Refusal::ThroughBrokenLink(new_target, broken) => (
            format!(
                "Cannot fix, the new target goes through the broken link {}. Repair that link, \
                 then run symfix again",
                broken.display()
            ),
            Path::new(new_target),
            &[],
        ),
        Refusal::NoSuchName(new_target) => (
            "Cannot fix, the new target does not exist, and no file under --to has its name".into(),
            Path::new(new_target),
            &[],
        ),
        Refusal::Unsearched(new_target) => (
            "Cannot fix, the new target does not exist, and a directory under --to that was not \
             read can hold a file with its name. Make it readable, then run symfix again"
                .into(),
            Path::new(new_target),
            &[],
        ),
        Refusal::Tie(files) => (
            format!(
                "Cannot fix, {} files under --to have this name. Choose one by hand",
                files.len()
            ),
            target,
            files,
        ),
        Refusal::Unproven(file) => (
            "Cannot fix, a directory under --to was not read, and it can hold a second file with \
             this name. Make it readable, or leave it out with --skip"
                .into(),
            target,
            slice::from_ref(file),
        ),
    };

    line(
        out,
        format_args!("{reason}: {} -> {}", link.display(), shown.display()),
    );
    for candidate in candidates {
        line(out, format_args!("  Candidate: {}", candidate.display()));
    }
}

/// Writes the line that names one repair, which `opening` says was made or was
/// only planned.
///
/// The report says `Fixed symlink by {phrase}: {link} -> {target}` for a repair
/// that happened and `Would fix symlink by {phrase}: ...` for one a dry run
/// planned. The two lines differ in their first words and in nothing else, so
/// they are one line here: a change to what a repair line names reaches both
/// wordings, and neither one can drift away from the other.
fn report_repair(out: &mut dyn Write, opening: &str, plan: &Repair) {
    line(
        out,
        format_args!(
            "{opening} symlink by {}: {} -> {}",
            plan.strategy().phrase(),
            plan.link().display(),
            Path::new(plan.target()).display()
        ),
    );
}

/// Reports one link the operating system refused to resolve, and counts it.
///
/// The line goes to the error stream, because it is a diagnostic and not a
/// finding: the tool asked a question about the target and got no answer, so it
/// knows nothing about that target and says so.
///
/// This never touches [`Summary::broken`], thus the closing summary of a run
/// with such links and no broken ones is still `No broken symlinks found.`.
/// That is deliberate, and the reason is the tool this port replaces: its
/// summary counts broken links, its diagnostics go to the error stream, and it
/// gives status 0 whatever it wrote there. A second summary line would be a new
/// number in the report of a tool whose report other things already read.
fn report_unresolvable(path: &Path, error: &io::Error, err: &mut dyn Write, summary: &mut Summary) {
    let Some(target) = read_target(path, err) else {
        return;
    };

    line(
        err,
        format_args!(
            "Error: cannot resolve {} -> {}: {error}",
            path.display(),
            target.display()
        ),
    );
    summary.errors += 1;
}

/// Reports one error the walk raised, and lets the walk go on.
///
/// `walkdir` does not always know which path an error belongs to: an error the
/// iterator raises about itself, such as a depth limit, carries none. There is
/// nothing to name in that line, so it drops the path and the colon and writes
/// the error alone. The `Warning: ` prefix stays either way, because that is
/// what a reader greps for.
///
/// This line names the path once. A `walkdir::Error` renders itself as `IO
/// error for operation on {path}: {io error}`, so a line that named the path
/// and then rendered the whole error would carry the path twice and read as
/// though two paths were meant. [`walkdir::Error::io_error`] gives the error
/// the operating system raised, which renders as its own message and nothing
/// else, so the line reads `Warning: cannot read {path}: {message}`.
///
/// An error that carries a path and no inner [`io::Error`] is a loop of links,
/// which only a walk that follows links can raise. This walk follows none, so
/// nothing reaches that arm today; it renders the whole error rather than
/// dropping the message, because a diagnostic that says less than the walk
/// knows is worse than one that says a path twice.
pub(crate) fn report_walk_error(err: &mut dyn Write, error: &walkdir::Error) {
    let Some(path) = error.path() else {
        line(err, format_args!("Warning: {error}"));
        return;
    };

    match error.io_error() {
        Some(io_error) => line(
            err,
            format_args!("Warning: cannot read {}: {io_error}", path.display()),
        ),
        None => line(
            err,
            format_args!("Warning: cannot read {}: {error}", path.display()),
        ),
    }
}

/// Whether the walk leaves `entry`, and everything under it, out.
///
/// The walk asks this about every entry it reaches, so the three conditions
/// below each answer a question a reader will have.
///
/// **The root is never skipped.** `filter_entry` asks about the root of the
/// walk as well as about everything under it, and a root the predicate refused
/// would give an empty walk with no account of why. So a caller who runs
/// `--dir ./node_modules --skip node_modules` — a skip carried in a shell alias
/// meeting a directory the caller named on purpose — gets the walk they asked
/// for. Depth zero is the root and nothing else.
///
/// **Only a directory is skipped.** A file that carries a skipped name costs
/// one `metadata` call to examine and hides nothing, and a *symbolic link* that
/// carries one is the very thing this tool exists to look at. `file_type`
/// describes the entry itself, because the walk does not follow links, thus it
/// is false for a link that points at a directory and such a link reaches the
/// classification like every other link.
///
/// **The comparison is on the file name and not on the path.** `--skip .git`
/// leaves out every `.git` in the tree, at every depth, which is what a caller
/// who writes it means.
fn skipped(options: &Options, entry: &DirEntry) -> bool {
    entry.depth() > 0
        && entry.file_type().is_dir()
        && options
            .skip
            .iter()
            .any(|name| name.as_os_str() == entry.file_name())
}
