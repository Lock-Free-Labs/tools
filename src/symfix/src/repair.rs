//! The contract of a repair: a strategy proposes a target, this module checks
//! exactly the target it will write, and the new link then takes the place of
//! the old one in one step.
//!
//! A strategy gives a [`Proposal`] and nothing more. [`Planner::plan`] checks the
//! proposals in their order, and the first one that resolves is the repair.
//! [`Repair`] has private fields, and its check is the only code that makes
//! one, thus no strategy can write a target that nobody checked. The tool this
//! port replaces has that defect: each of its two repair branches checks one
//! path and writes another.

use std::cell::OnceCell;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::files::{Files, Named};
use crate::planned::Planned;
use crate::remap::{place_of, Roots};
use crate::scan::LinkState;
use crate::{line, Fix, Options};

/// How many names the replacement tries before it gives the collision back.
///
/// A name carries the process id, a nanosecond stamp and a counter, so a
/// collision needs two processes to land on the same nanosecond. A few names
/// are thus enough, and a bounded count keeps a directory that answers
/// `AlreadyExists` for some other reason from becoming an endless loop.
const NAME_ATTEMPTS: usize = 16;

/// Which strategy built a new target. It decides the message the run prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    /// The new target is the old one with a string in front of it.
    Prepend,
    /// The new target is the old one with a prefix taken off the front.
    Remove,
    /// The new target is the same path below a different root.
    Remap,
    /// The new target is the one file below a different root that has the name
    /// of the old target.
    Basename,
}

impl Strategy {
    /// The phrase that names this strategy in the report.
    ///
    /// The report says `Fixed symlink by {phrase}` for a repair that happened,
    /// so the wording of a strategy lives with the strategy and not at the line
    /// that prints it.
    #[must_use]
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Prepend => "prepending",
            Self::Remove => "removing prefix",
            Self::Remap => "remapping",
            Self::Basename => "matching the basename",
        }
    }

    /// What the debug lines call a target that this strategy built.
    fn candidate(self) -> &'static str {
        match self {
            Self::Prepend => "Prepended target",
            Self::Remove => "Target with removed prefix",
            Self::Remap => "Remapped target",
            Self::Basename => "Matched target",
        }
    }
}

/// A target that a strategy built, and that nobody checked yet.
#[derive(Debug, Clone)]
pub struct Proposal {
    /// The exact bytes the strategy wants in the new link.
    pub target: OsString,
    /// The strategy that built [`Proposal::target`].
    pub strategy: Strategy,
}

/// A repair of one broken link, whose new target resolves from the directory of
/// that link.
///
/// A value of this type is the proof that the check passed. Its fields are
/// private and it holds the link beside the target, so [`Planner::carry_out`]
/// writes the target that was checked, into the link that it was checked for:
///
/// ```compile_fail,E0451
/// use symfix::repair::{Repair, Strategy};
///
/// let unchecked = Repair {
///     link: "link".into(),
///     target: "nobody-checked-this".into(),
///     strategy: Strategy::Prepend,
/// };
/// ```
#[derive(Debug)]
pub struct Repair {
    /// The broken link.
    link: PathBuf,
    /// The exact bytes that were checked, and that go into the new link.
    target: OsString,
    /// The strategy that built [`Repair::target`].
    strategy: Strategy,
}

/// Why a run that had to repair a link did not repair it.
#[derive(Debug)]
pub enum Refusal {
    /// The target of the link is not under the old root of the run.
    Outside,
    /// No text edit gave a target that resolves.
    NoEdit,
    /// The new target, which this holds, does not exist.
    Missing(OsString),
    /// The operating system gave no answer about the new target, which this
    /// holds first. It holds the reason second. The target can be there, so no
    /// other file takes its place.
    Unreadable(OsString, io::Error),
    /// The new target, which this holds, is there, and it is a broken link
    /// itself. It is the right target as soon as that link works.
    AlsoBroken(OsString),
    /// The new target, which this holds, does not exist, and no file below the
    /// new root has its name.
    NoSuchName(OsString),
    /// The new target, which this holds, does not exist, and the run did not
    /// read the whole tree below the new root, so it does not know if a file
    /// there has its name.
    Unsearched(OsString),
    /// These files below the new root all have the name of the target. A name is
    /// not an identity, so the run does not choose between them.
    Tie(Vec<PathBuf>),
    /// This file has the name of the target, and the run did not read the whole
    /// tree below the new root, so it does not know that there is only one.
    Unproven(PathBuf),
}

/// Why the check of a [`Proposal`] failed. Each variant holds the target.
#[derive(Debug)]
enum Rejected {
    /// Nothing is at the target, or the target names nothing.
    Absent(OsString),
    /// The operating system gave no answer about the target, for this reason.
    Unreadable(OsString, io::Error),
}

impl From<Rejected> for Refusal {
    fn from(rejected: Rejected) -> Self {
        match rejected {
            Rejected::Absent(target) => Self::Missing(target),
            Rejected::Unreadable(target, error) => Self::Unreadable(target, error),
        }
    }
}

/// Finds the repairs of one run.
///
/// It holds what the run learns once and uses for each link.
#[derive(Debug)]
pub struct Planner<'a> {
    /// The options of the run.
    options: &'a Options,
    /// The files below the new root. The first link that needs them pays for the
    /// walk, thus a run that needs no name pays nothing.
    files: OnceCell<Files>,
    /// The repairs that a dry run planned. A real run has none.
    planned: Planned,
}

impl<'a> Planner<'a> {
    /// A planner for a run with `options`.
    #[must_use]
    pub fn new(options: &'a Options) -> Self {
        Self {
            options,
            files: OnceCell::new(),
            planned: Planned::default(),
        }
    }

    /// What the operating system says about `path`, after the repairs that
    /// this planner planned in a dry run.
    pub(crate) fn classify(&self, path: &Path) -> LinkState {
        self.planned.classify(path)
    }

    /// Carries out `repair`. A dry run records it, so that each later question
    /// counts with it. A real run writes it. This is the one place where the
    /// two kinds of run differ.
    ///
    /// # Errors
    ///
    /// Gives back the error the operating system raised while it made the new
    /// link or while that link took the place of the old one. A failed repair
    /// leaves the old link in its place and leaves nothing beside it. A dry
    /// run gives no error.
    pub fn carry_out(&mut self, repair: &Repair) -> io::Result<()> {
        if self.options.dry_run {
            self.planned.add(repair);
            return Ok(());
        }
        repair.apply()
    }

    /// Finds the repair of the broken link at `link`, which holds `target`
    /// today.
    ///
    /// `None` says that the run repairs nothing, so there was no question to
    /// answer. A [`Refusal`] says why there is no repair.
    ///
    /// The text edits propose in an order, and the first proposal that passes
    /// the check ends the search. A proposal that fails the check leaves the
    /// next one its turn, and there is no flag that can disagree with the order.
    pub fn plan(
        &self,
        link: &Path,
        target: &OsStr,
        err: &mut dyn Write,
    ) -> Option<Result<Repair, Refusal>> {
        match &self.options.fix {
            Fix::ReportOnly => None,
            Fix::Edit(edit) => Some(
                edit.proposals(target)
                    .find_map(|proposal| Repair::check(self, link, target, proposal, err).ok())
                    .ok_or(Refusal::NoEdit),
            ),
            Fix::Remap {
                roots,
                match_basename,
            } => Some(self.remap(roots, *match_basename, link, target, err)),
        }
    }

    /// Finds the repair of a link into a tree that moved.
    ///
    /// The same path below the new root always comes first. The name of the
    /// target is a weaker clue, so the run looks for it only when the caller
    /// asked, and only when there is nothing at that path. A path that the
    /// operating system cannot read can hold the target, so it ends the search.
    fn remap(
        &self,
        roots: &Roots,
        match_basename: bool,
        link: &Path,
        target: &OsStr,
        err: &mut dyn Write,
    ) -> Result<Repair, Refusal> {
        let stale = roots
            .stale(link, target, &self.planned)
            .ok_or(Refusal::Outside)?;

        let missing = match Repair::check(self, link, target, stale.moved(), err) {
            Ok(repair) => return Ok(repair),
            Err(Rejected::Absent(missing)) => missing,
            Err(unreadable) => return Err(unreadable.into()),
        };

        // A link can be at the right path and not work yet. A search for a name
        // then finds a different file. `symlink_metadata` does not follow a
        // link, so it finds that link. An entry that works is no such link: a
        // target that ends in a separator can be absent while its entry is a
        // file. The link of this repair is not such a target.
        let new_path = self
            .planned
            .entry(&resolved(link.parent().unwrap_or(link), &missing));
        if fs::symlink_metadata(&new_path).is_ok()
            && !matches!(self.classify(&new_path), LinkState::Intact)
            && place_of(&new_path) != place_of(link)
        {
            return Err(Refusal::AlsoBroken(missing));
        }
        if !match_basename {
            return Err(Refusal::Missing(missing));
        }
        let Some(name) = stale.name() else {
            return Err(Refusal::Missing(missing));
        };
        let new_root = roots.new_root();
        let files = self
            .files
            .get_or_init(|| Files::below(new_root, self.options, err));
        match files.named(name) {
            Named::Nothing => Err(Refusal::NoSuchName(missing)),
            Named::Unread => Err(Refusal::Unsearched(missing)),
            Named::One(file) => {
                Repair::check(self, link, target, stale.matched(file), err).map_err(Refusal::from)
            }
            Named::Unproven(file) => Err(Refusal::Unproven(new_root.join(file))),
            Named::Many(files) => Err(Refusal::Tie(
                files.iter().map(|file| new_root.join(file)).collect(),
            )),
        }
    }
}

impl Repair {
    /// Checks `proposal` for the link at `link`, which holds `old` today, and
    /// gives the target back, with the reason, when the check fails.
    ///
    /// The check asks about the path that the new link will resolve to, as
    /// [`resolved`] names it. [`Planner::classify`] gives the answer. The walk
    /// never rewrites a link that it does not understand. For a new target, the
    /// error [`io::ErrorKind::NotADirectory`] proves that nothing is there,
    /// because a file is on the way. Thus the target is absent, as it is when
    /// the classification is [`LinkState::Broken`].
    ///
    /// A target with no bytes in it is refused before that question, because the
    /// question cannot answer for it. The directory that holds the link, joined
    /// with nothing, is that directory again, and the directory is there. A run
    /// that took that answer wrote an empty target over the link, and the text
    /// that the link held was then gone from the only place that held it.
    /// `--remove-to-fix /old/path/` builds such a target for each link whose
    /// whole target is `/old/path/`.
    ///
    /// A link with no parent directory gets no repair. A walk finds each link in
    /// a directory, so such a link cannot come out of one.
    fn check(
        planner: &Planner<'_>,
        link: &Path,
        old: &OsStr,
        proposal: Proposal,
        err: &mut dyn Write,
    ) -> Result<Self, Rejected> {
        let Proposal { target, strategy } = proposal;
        let options = planner.options;
        let Some(link_dir) = link.parent() else {
            return Err(Rejected::Absent(target));
        };
        let mut debug = |message: fmt::Arguments<'_>| {
            if options.verbose {
                line(err, message);
            }
        };

        debug(format_args!(
            "Attempting to fix by {}: {}: {} -> {}",
            strategy.phrase(),
            link.display(),
            Path::new(old).display(),
            Path::new(&target).display()
        ));

        if target.is_empty() {
            debug(format_args!(
                "{} is empty: {}",
                strategy.candidate(),
                link.display()
            ));
            return Err(Rejected::Absent(target));
        }

        match planner.classify(&resolved(link_dir, &target)) {
            LinkState::Intact => Ok(Self {
                link: link.to_path_buf(),
                target,
                strategy,
            }),
            LinkState::Unresolvable(error) if error.kind() != io::ErrorKind::NotADirectory => {
                debug(format_args!(
                    "{} cannot be read: {} -> {}: {error}",
                    strategy.candidate(),
                    link.display(),
                    Path::new(&target).display()
                ));
                Err(Rejected::Unreadable(target, error))
            }
            LinkState::Broken | LinkState::Unresolvable(_) => {
                debug(format_args!(
                    "{} does not exist: {} -> {}",
                    strategy.candidate(),
                    link.display(),
                    Path::new(&target).display()
                ));
                Err(Rejected::Absent(target))
            }
        }
    }

    /// The broken link that this repair is for.
    #[must_use]
    pub fn link(&self) -> &Path {
        &self.link
    }

    /// The target that was checked, and that [`Planner::carry_out`] writes.
    #[must_use]
    pub fn target(&self) -> &OsStr {
        &self.target
    }

    /// The strategy that built the target.
    #[must_use]
    pub fn strategy(&self) -> Strategy {
        self.strategy
    }

    /// Replaces the link so that it holds the checked target, in one step.
    ///
    /// It is private, because a repair of a dry run can depend on a repair
    /// that is only planned. [`Planner::carry_out`] decides if it is written.
    fn apply(&self) -> io::Result<()> {
        replace(&self.link, &self.target)
    }
}

/// The path the operating system will resolve the new link to.
///
/// The Go tool writes the unresolved candidate into the new link and checks
/// `filepath.Join(dir, candidate)`. `filepath.Join` **appends** an absolute
/// second argument rather than replacing the first, so the two spellings agree
/// only while the candidate stays relative. With an absolute candidate the Go
/// tool checks one path, writes another, prints `Fixed symlink by prepending:`,
/// and leaves a different broken link in place of the old one.
///
/// `Path::join` **replaces** the first path when the second is absolute, which
/// is exactly how the operating system resolves a symlink: a relative target
/// resolves against the directory that holds the link, and an absolute target
/// resolves against the root. So this function names the path the link will
/// resolve to, and not a second spelling of it. The check and the write thus
/// name the same file.
///
/// That holds for every target but one. A target with no bytes in it names no
/// file at all, while `link_dir.join("")` gives `link_dir` back, so this
/// function would answer about the directory that holds the link.
/// [`Repair::check`] refuses an empty target before it reaches this call, which
/// is what keeps the sentence above true of everything that arrives here.
fn resolved(link_dir: &Path, target: &OsStr) -> PathBuf {
    link_dir.join(target)
}

/// Replaces the symlink at `link` so that it holds `target`, in one step.
///
/// The new link is made under a name of its own in the directory that holds
/// `link`, and then renamed over `link`. `rename` over a symlink is atomic on
/// macOS and on Linux, so a process that dies during the repair leaves either
/// the old link or the new one, and never no link at all. The Go tool calls
/// `os.Remove` and then `os.Symlink`, and a death between those two leaves the
/// path empty.
///
/// That guarantee is not visible to a black box test in one thread: both
/// designs end with the same link on the disk. So the tests pin what is
/// visible — a repair leaves no temporary entry behind, on the path where the
/// rename works and on the path where it fails.
///
/// # Errors
///
/// Gives back the error the operating system raised while it made the new link
/// or while that link took the place of the old one. A failed rename takes the
/// temporary link away again, so a repair that fails leaves nothing behind.
fn replace(link: &Path, target: &OsStr) -> io::Result<()> {
    // A link that a walk found always sits in a directory. A bare name has an
    // empty parent, and joining onto an empty path gives the bare name back, so
    // the temporary link is a sibling of the old one either way.
    let link_dir = link.parent().unwrap_or_else(|| Path::new(""));

    for _ in 0..NAME_ATTEMPTS {
        let temporary = link_dir.join(temporary_name());
        match create_symlink(target, &temporary) {
            Ok(()) => {
                return match fs::rename(&temporary, link) {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        // `remove_file` takes a symlink away without following
                        // it, thus this removes the link that was just made and
                        // never the file it names.
                        let _ = fs::remove_file(&temporary);
                        Err(error)
                    }
                };
            }
            // Another repair, in this process or in another one, holds this
            // name. Take the next one.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "no free temporary name in {} after {NAME_ATTEMPTS} tries",
            link_dir.display()
        ),
    ))
}

/// A name for the new link, before it takes the place of the old one.
///
/// The name carries the process id, the current nanosecond and a counter that
/// belongs to the whole process, so two threads of one process, two processes
/// on one machine, and one thread that repairs two links inside one nanosecond
/// all get names of their own. The leading dot keeps the name out of a listing
/// that hides dot files, for the moment it exists.
fn temporary_name() -> OsString {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    // A clock that answers with a time before the epoch says nothing useful
    // about uniqueness, and the counter carries that on its own.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

    OsString::from(format!(".symfix-{}-{nanos}-{counter}", std::process::id()))
}

/// Makes a symbolic link at `link` that holds `target`.
#[cfg(unix)]
fn create_symlink(target: &OsStr, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Windows needs the kind of the target at the moment the link is made, and it
/// needs a privilege the user does not hold by default. This port does not
/// guess at either one.
#[cfg(not(unix))]
fn create_symlink(target: &OsStr, link: &Path) -> io::Result<()> {
    let _ = (target, link);
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "symfix cannot create symlinks on this platform",
    ))
}
