//! lock — the files that stop two `swt` runs interleaving in one repository,
//! and the guarantee that they are always let go of again.
//!
//! There are two locks, because they protect two things for very different
//! times:
//!
//! - **The merge lock**, `swt.lock`, stops two `swt merge` runs interleaving. A
//!   merge can hold it for minutes, because a rebase runs the green check again
//!   under it.
//! - **The worktree lock**, `swt-worktrees.lock`, covers one short change to the
//!   worktrees that git has on record. `git worktree add` creates the `commondir`
//!   file of its entry, and then it writes the content. Each git command that
//!   reads all entries between the two steps stops with `fatal: failed to read
//!   … commondir` (issue #666). No green check runs under this lock, so the
//!   checks of parallel runs stay parallel. `swt create` takes it for the add,
//!   and each removal of a worktree takes it too. `swt list` takes it only for a
//!   second read, after git failed to read the entries.
//!
//! A merge holds both for its removal. It takes the merge lock first, and nothing
//! takes the two in the other order, so they cannot deadlock.
//!
//! Three more things are load-bearing here and none of them is obvious from the
//! outside.
//!
//! **Where a lock lives.** It is a file inside the git directory *shared*
//! by every worktree of the repository, which is what `git rev-parse
//! --git-common-dir` names. Not `<worktree>/.git/swt.lock`: `.git` is a
//! directory only in the main worktree, and in a linked worktree — the only
//! place the workflow `swt` exists for ever merges from — it is a regular file
//! holding `gitdir: …`, so joining onto it is an `ENOTDIR`. The common dir is
//! also exactly the serialization *scope* wanted: two `swt merge` runs launched
//! from two different worktrees of one repository must contend for the same
//! file.
//!
//! **That it is always released.** [`LockGuard`]'s [`Drop`] covers a region that
//! returns and a region that panics; [`release_all_held_locks`] covers the third
//! path, a process that exits from inside the region without unwinding anything.
//! A process-global registry of the locks *this* process created is what that
//! last one drains. The registry also holds the owner token of each lock,
//! because a path can change its owner. A region that lasts longer than the
//! staleness window loses its lock to a waiter, which then creates its own file
//! at the same path. Each release removes the file only while it still holds the
//! token of this process. Without that check, two runs get into one locked
//! region. The waiter can also be this process, when the signal teardown takes a
//! lock that the main thread holds. Each guard thus holds its token too, and it
//! releases nothing when the registry holds a newer one. The registry stays
//! borrowed while a lock file appears or goes and the registry records that
//! change, so the signal teardown never reads between the two.
//!
//! **That a reap only ever removes the file it judged.** A lock older than the
//! staleness window is presumed abandoned, and deleting it is the one place
//! `swt` removes a file it did not create. The verdict comes from an mtime,
//! which names no particular file, so every lock carries its creator's
//! [`UniqueToken`] and [`reap_corpse`] confirms that token is still there
//! immediately before the unlink: a corpse cleared and replaced by a live
//! successor in the meantime is left alone rather than deleted out from under
//! its holder, and a corpse cleared and *not* replaced is reported as the free
//! path it is, since what the acquisition retries is the path rather than the
//! unlink. Two adjacent syscalls still separate that confirmation from the
//! unlink, which no portable filesystem call closes; what the token removes is
//! the far wider window that used to run from the staleness verdict all the way
//! to the delete.

#[cfg(test)]
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::create::UniqueToken;
use crate::git::{git_must, run_git};
use crate::teardown::arm_signal_teardown;
use shellquote::shell_quote;

/// Basename of the merge lock, inside the repository's shared git directory.
const LOCK_FILE: &str = "swt.lock";

/// Basename of the worktree lock, in the same directory as [`LOCK_FILE`].
const WORKTREE_LOCK_FILE: &str = "swt-worktrees.lock";

/// The git query that names the directory shared by every worktree of a repo.
const GIT_COMMON_DIR_ARGS: [&str; 2] = ["rev-parse", "--git-common-dir"];

/// What `swt` says when it gives up waiting for somebody else's merge.
const TIMEOUT_MESSAGE: &str = "Timed out waiting for parent repo lock.\n";

/// Status `swt` exits with when it cannot take the lock. The conventional "this
/// did not work" status, distinct from the `2` reserved for a usage error.
const LOCK_FAILURE_EXIT_STATUS: i32 = 1;

/// Lock files this process created and is still responsible for removing, each
/// with the owner token that the file held.
///
/// Process-global because the responsibility is: teardown triggered from
/// anywhere has to be able to find every lock this process owns, whichever call
/// created it. The token is what makes removal *safe* — see [`release`]. A newer
/// lock of this process at the same path replaces the entry.
///
/// A borrow covers each change of a lock file together with the change of the
/// map. Another thread thus finds each lock file of this process in the map.
static HELD_LOCKS: Mutex<BTreeMap<PathBuf, Vec<u8>>> = Mutex::new(BTreeMap::new());

/// Borrows the registry, ignoring poisoning.
///
/// Refusing to release a lock because some other thread panicked while holding
/// this mutex would leave a stale lock behind until its reap — precisely the
/// failure this module exists to prevent. There is no half-updated map to
/// protect against either: every mutation is a single insert, removal or take.
fn held_locks() -> MutexGuard<'static, BTreeMap<PathBuf, Vec<u8>>> {
    HELD_LOCKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives up the lock at `path` of the guard that holds the token `owner`. It
/// acts only if the registry entry of `path` still holds that token. It then
/// deregisters the lock, and removes the file if the file also holds the token.
///
/// The two checks cover three successors. [`release_all_held_locks`] may already
/// have dropped this lock on the way out of the process, after which another
/// `swt` is free to create its own file at the same path. A waiter can also reap
/// this lock after [`LockTimings::stale_after`], and then create its own file.
/// This process can do the same, and then the registry holds the token of the
/// newer lock. Removing any of these files would let two runs into one locked
/// region.
fn release(path: &Path, owner: &[u8]) {
    // Borrowed until the file is gone. A signal teardown that finds the registry
    // empty ends the process, and the file then stays behind.
    let mut registry = held_locks();
    if registry.get(path).is_some_and(|held| held == owner) {
        registry.remove(path);
        // Best effort: a lock that stays is reaped after the staleness window.
        remove_if_owned_by(path, owner);
    }
}

/// Removes the lock file at `lock_path`, but only while it holds the token
/// `owner`.
///
/// Returns whether the path is now free — freed by this unlink, or already free
/// because somebody else removed the file first. A file with a different token,
/// or one that cannot be read, stays and the answer is `false`.
fn remove_if_owned_by(lock_path: &Path, owner: &[u8]) -> bool {
    match fs::read(lock_path) {
        // Still the file of that owner. Fall through to the unlink.
        Ok(current) if current == owner => {}
        // A different lock stands at this path.
        Ok(_) => return false,
        // Gone rather than changed. The path is free, which is the whole of what
        // this answer is asked, so saying so sends a reaping caller straight
        // back to `O_EXCL` instead of waiting out a backoff on a lock that is no
        // longer there.
        Err(err) if err.kind() == ErrorKind::NotFound => return true,
        // There but unreadable. Nothing about this file can be confirmed, so
        // nothing about it is removed — the same refusal a `None` owner gets
        // from [`reap_corpse`].
        Err(_) => return false,
    }
    match fs::remove_file(lock_path) {
        Ok(()) => true,
        // Already gone: a competing removal, one syscall later. The path is free
        // either way.
        Err(err) => err.kind() == ErrorKind::NotFound,
    }
}

/// Removes every lock file this process is currently holding, and never one it
/// did not create. A file that no longer holds the token of this process stays:
/// a waiter reaped the lock of this process and created that file.
///
/// This is the third release path, the one no destructor can cover: a process
/// that exits from inside a locked region unwinds nothing, so [`LockGuard`]'s
/// [`Drop`] never runs and the lock outlives its owner — blocking every later
/// run that takes the same lock, until [`LockTimings::stale_after`].
///
/// # Contract for the signal handling that calls this
///
/// `swt`'s signal teardown is expected to call this on every path that ends the
/// process, and it is built to be called that way:
///
/// - **Idempotent and latched.** The registry is emptied up front, so a second
///   call — a signal arriving after an explicit release — finds nothing left to
///   do rather than repeating work. The registry stays borrowed until the files
///   are gone, so a different thread cannot read it as empty before that.
/// - **Safe to interleave with a live region.** A [`LockGuard`] still on the
///   stack when this runs will find its path already gone from the registry and
///   remove nothing, so a lock a *successor* process has since taken is never
///   deleted out from under it.
/// - **Not async-signal-safe.** It takes a mutex and touches the filesystem, so
///   it must be called from ordinary code — a signal-handling thread, or an
///   exit hook — never from inside a raw `signal(2)` handler.
pub fn release_all_held_locks() {
    let mut registry = held_locks();
    // Latched by taking the locks out of the registry up front.
    for (path, owner) in std::mem::take(&mut *registry) {
        // Best effort: the process is going down and there is nothing useful to
        // report to.
        remove_if_owned_by(&path, &owner);
    }
}

/// Reports whether this process is holding any lock file right now.
///
/// The signal teardown asks before it decides what a signal means: a lock this
/// process created is one of the two things a signal would orphan, and a lock
/// left behind blocks every later run that takes the same lock, until its reap.
/// The answer is also what keeps `swt` from changing what a signal means in a
/// window where it owns nothing. While a lock is created or released, the
/// answer waits until the file and the registry agree.
pub(crate) fn holds_any_lock() -> bool {
    !held_locks().is_empty()
}

/// Ownership of one lock file, released on every path out of the locked region
/// that unwinds — a normal return and a panic alike. It releases only the lock
/// that it created, and not a newer lock at the same path.
struct LockGuard {
    /// The lock file this guard is responsible for.
    path: PathBuf,
    /// The token that the file held when this guard created it.
    owner: Vec<u8>,
}

impl LockGuard {
    /// Creates the lock file at `path` with `O_EXCL`, and records it as this
    /// process's responsibility with what the file holds.
    ///
    /// The registry stays borrowed from the creation to the record. The signal
    /// thread asks the registry before it ends the process, thus it waits, and it
    /// never sees a lock file of this process that the registry does not name.
    ///
    /// # Errors
    ///
    /// Returns the error of the creation. Its kind is
    /// [`ErrorKind::AlreadyExists`] when somebody else holds the lock.
    fn create(path: &Path) -> io::Result<Self> {
        // Armed before the borrow. The other order leaves an instant in which
        // the registry names a lock and no thread is reading the signals that
        // would release it. In the test build, the arming also reads the
        // registry, which deadlocks under the borrow. Arming early is free — a
        // signal that finds nothing at risk keeps its default disposition.
        arm_signal_teardown();
        let mut registry = held_locks();
        // `create_new` is `O_CREAT | O_EXCL`: the kernel decides who wins, so
        // two processes reaching here at the same instant cannot both succeed.
        // Anything short of that — probing for the file and then creating it —
        // has a window between the two calls, and that window is the bug.
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        // The lock is the file's *existence*, not the open handle, so the handle
        // is let go as soon as the owner token is in it: keeping it would only
        // add a second thing to get right on the release path, and a process
        // that dies still leaves the file behind either way — which is what the
        // staleness reap is for, and what the token in it makes safe.
        //
        // Deliberately best effort. A token that could not be written costs this
        // lock only its name in somebody's future reap — it still excludes, and
        // it reads back as the old format or as a part of a token, which is
        // reapable. Failing out here instead would leak the lock and block the
        // repository.
        let _ = file.write_all(UniqueToken::mint().to_string().as_bytes());
        drop(file);
        // The registry records what the file holds, not the token that this run
        // made. After a failed or short write, the two differ, and the run must
        // still release its own lock.
        let owner = lock_owner(path).unwrap_or_default();
        registry.insert(path.to_path_buf(), owner.clone());
        Ok(Self {
            path: path.to_path_buf(),
            owner,
        })
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        release(&self.path, &self.owner);
    }
}

/// The wait after which a run says that it waits for a lock. The usual holder of
/// the worktree lock is done sooner, so parallel creates stay quiet.
const NOTICE_AFTER: Duration = Duration::from_secs(2);

/// The durations that govern the acquisition loop.
///
/// Separated from the loop so a test can drive it in milliseconds. At the values
/// `swt` actually ships with, a test cannot wait out the timeout or the staleness
/// window.
#[derive(Debug, Clone, Copy)]
struct LockTimings {
    /// Age past which a waiting run presumes an existing lock abandoned, and reaps
    /// it. The age is a guess. A live holder that needs more time than this loses
    /// its lock to the waiter, and the two regions then overlap. The value is thus
    /// much longer than the usual region. The late holder leaves the lock of its
    /// successor in place, see [`release`].
    stale_after: Duration,
    /// How long to keep waiting for somebody else's lock before giving up.
    wait_at_most: Duration,
    /// Pause between acquisition attempts.
    retry_every: Duration,
    /// How long to wait before the run says that it waits.
    notice_after: Duration,
}

impl LockTimings {
    /// The values the merge lock runs with.
    const MERGE: Self = Self {
        stale_after: Duration::from_secs(60 * 60),
        wait_at_most: Duration::from_secs(10 * 60),
        retry_every: Duration::from_secs(1),
        notice_after: NOTICE_AFTER,
    };

    /// The values the worktree lock runs with.
    ///
    /// The wait is longer than the staleness window. A run that a SIGKILL stops
    /// under the lock thus delays the next `swt create`, but it does not make it
    /// fail. The window is long, because a `post-checkout` hook and a large
    /// checkout are part of `git worktree add`. The retry is short, because the
    /// usual holder is done in less than a second.
    const WORKTREES: Self = Self {
        stale_after: Duration::from_secs(10 * 60),
        wait_at_most: Duration::from_secs(15 * 60),
        retry_every: Duration::from_millis(50),
        notice_after: NOTICE_AFTER,
    };

    /// The values of work that goes on without the worktree lock when the wait
    /// is up: a removal, or a read of the worktrees. See
    /// [`with_worktree_lock_if_free_in_time`].
    ///
    /// The wait is short, because the wait of a removal can be the answer to a
    /// Ctrl-C. It is still much longer than the moment in which an entry is
    /// incomplete, and that moment is at the start of an add.
    const WORKTREES_BEST_EFFORT: Self = Self {
        wait_at_most: Duration::from_secs(60),
        ..Self::WORKTREES
    };
}

/// One lock of a repository: its file, its durations, and what a user reads when
/// a run cannot take it.
struct RepoLock {
    /// Basename of the lock file, inside the shared git directory.
    file: &'static str,
    /// What the messages call the lock.
    name: &'static str,
    /// The durations of the acquisition loop.
    timings: LockTimings,
    /// Builds the message of a run that gave up. It gets the path of the file.
    timed_out: fn(&Path) -> String,
}

impl RepoLock {
    /// The lock that serializes `swt merge` runs.
    const MERGE: Self = Self {
        file: LOCK_FILE,
        name: "parent repo lock",
        timings: LockTimings::MERGE,
        timed_out: |_| TIMEOUT_MESSAGE.to_string(),
    };

    /// The lock that serializes the changes to the worktrees of a repository.
    const WORKTREES: Self = Self {
        file: WORKTREE_LOCK_FILE,
        name: "worktree lock",
        timings: LockTimings::WORKTREES,
        timed_out: worktree_timeout_message,
    };
}

/// The message of a run that gave up on the worktree lock at `lock_path`.
///
/// It gives the command that removes the file, because a file that this user
/// cannot read is never reaped, and then no wait is long enough.
fn worktree_timeout_message(lock_path: &Path) -> String {
    format!(
        "Timed out waiting for the worktree lock: a different swt run changes the worktrees of \
         this repository.\n\
         Run the command again when that run is done. If no other swt run is active, remove the \
         lock file first:\n  rm -f {}\n",
        shell_quote(&lock_path.to_string_lossy())
    )
}

/// The notice of a run that waits for a lock that a different run holds.
///
/// `name` is what the messages call the lock, `lock_path` its file, and
/// `wait_at_most` the longest wait. The notice gives the command that removes
/// the file, because a run that a SIGKILL stopped leaves it behind.
fn waiting_message(name: &str, lock_path: &Path, wait_at_most: Duration) -> String {
    format!(
        "Waiting for the {name}: a different swt run holds it. The wait ends after {} min at \
         most.\n\
         If no other swt run is active, remove the lock file:\n  rm -f {}\n",
        wait_at_most.as_secs().div_ceil(60),
        shell_quote(&lock_path.to_string_lossy())
    )
}

/// Writes a [`waiting_message`] to stderr, and drops the error of the write.
///
/// `name`, `lock_path`, and `wait_at_most` are those of the message.
fn print_waiting_notice(name: &str, lock_path: &Path, wait_at_most: Duration) {
    let message = waiting_message(name, lock_path, wait_at_most);
    // Not `eprint!`: it panics on a closed stderr, and that stops a removal.
    let _ = io::stderr().write_all(message.as_bytes());
}

/// Why a locked region never ran.
///
/// Reported as a value rather than acted on, so the *caller* decides what it
/// means — which is also what lets both cases be asserted in a test without
/// taking the test binary down with them.
#[derive(Debug)]
enum LockFailure {
    /// Somebody else held the lock for longer than [`LockTimings::wait_at_most`].
    TimedOut,
    /// The lock file could not be created for a reason other than "it already
    /// exists" — a missing git directory, a read-only filesystem — so waiting
    /// would never help.
    Unusable(io::Error),
}

impl LockFailure {
    /// The message `swt` prints before giving up.
    ///
    /// `lock` is the lock that could not be taken, and `lock_path` its file.
    fn message(&self, lock: &RepoLock, lock_path: &Path) -> String {
        match self {
            Self::TimedOut => (lock.timed_out)(lock_path),
            Self::Unusable(err) => format!(
                "Could not create the {} at {}: {err}\n\
                 Make sure that you can write to that directory, then run the command again.\n",
                lock.name,
                lock_path.display()
            ),
        }
    }
}

// Test-only interposition point inside the stale-lock reap, sitting between
// the verdict that a lock is a corpse and the removal that acts on that
// verdict.
//
// The interleaving the reap has to survive — a corpse cleared and replaced by a
// live successor's lock in the gap between two adjacent syscalls — cannot be
// produced by sleeping and hoping, and a probabilistic test of it would be a
// flake that blocks unrelated commits. A test installs a closure here instead
// and stands the successor's lock up at exactly the wrong moment.
//
// Thread local rather than process global so two tests running concurrently in
// one binary cannot see each other's interposer, and `#[cfg(test)]` so the
// shipped binary carries neither the slot nor a branch on it.
#[cfg(test)]
thread_local! {
    static REAP_INTERPOSER: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// Runs the test interposer, if this thread installed one.
///
/// Compiles to an empty function outside tests, where there is nothing to
/// install it.
fn interpose_before_reap() {
    #[cfg(test)]
    REAP_INTERPOSER.with(|slot| {
        if let Some(interposer) = slot.borrow_mut().as_mut() {
            interposer();
        }
    });
}

/// Reads the token whoever created a lock file wrote into it. The reap reads it
/// to identify a file *before* the staleness verdict, and the run that created a
/// file reads it to record what the file holds.
///
/// `None` means no owner could be established: the file has gone, or it cannot
/// be read. Either way a reap cannot say which file the coming verdict is
/// about, so a `None` refuses the reap outright and the lock is waited out
/// rather than removed. The two are told apart only at the confirmation read in
/// [`reap_corpse`], where a file that has gone is a freed path rather than an
/// unidentifiable one.
///
/// An *empty* answer is a real identity rather than a missing one. It is what
/// every lock an older `swt` created carries, and it matches itself, so an
/// abandoned old-format lock — or one whose token was lost to a failed write —
/// is still reaped instead of blocking the repository forever.
fn lock_owner(lock_path: &Path) -> Option<Vec<u8>> {
    fs::read(lock_path).ok()
}

/// Removes a lock judged stale, but only while the file at that path is still
/// the one that was judged.
///
/// `owner` is the token read *before* the staleness verdict; the file's token is
/// read once more here and the unlink happens only if the two agree. Returns
/// whether the path is now free — freed by this unlink, or already free because
/// a competing waiter cleared the same corpse first, since the caller retries on
/// the path rather than on who emptied it. A refused reap answers `false` and
/// falls through to the ordinary backoff rather than spinning on a lock it will
/// keep declining to remove.
fn reap_corpse(lock_path: &Path, owner: Option<&[u8]>) -> bool {
    interpose_before_reap();
    // A lock whose owner could not be established is never removed. An mtime
    // says nothing about *which* file it belongs to, and this is the one place
    // `swt` deletes a file it did not create, so an unidentifiable one is left
    // for the wait to time out on and report.
    let Some(owner) = owner else {
        return false;
    };
    // A different token means that somebody stood a different lock up in the
    // corpse's place between the staleness verdict and here. It is not a corpse.
    // A file that is gone means that a competing waiter reaped the same corpse.
    remove_if_owned_by(lock_path, owner)
}

/// Resolves the file of one lock of a repository.
///
/// `repo_root` is any worktree root of the repository, and `lock` the lock.
/// Returns the absolute path of the one file that this lock has in that
/// repository: from the main worktree git answers with
/// a path relative to its cwd (`.git`), which is resolved against the root, and
/// from a linked worktree it answers with the shared git directory's absolute
/// path, which [`Path::join`] takes whole. Either way both worktrees name one
/// file.
///
/// Exits the process with git's own message if git cannot answer — which is
/// safe here precisely because it happens before anything is locked.
fn lock_path_or_exit(repo_root: &Path, lock: &RepoLock) -> PathBuf {
    // Asking git rather than assuming a layout is the whole point: `.git` is a
    // directory only in the main worktree. `join` resolves the relative answer
    // against the root and takes the absolute one whole, which is exactly the
    // `resolve(repoRoot, commonDir)` the original performs.
    let common_dir = git_must(GIT_COMMON_DIR_ARGS, Some(repo_root));
    repo_root.join(common_dir).join(lock.file)
}

/// Takes a lock file, retrying until it can be created.
///
/// The internal entrance every timing decision goes through, so a test can drive
/// the loop in milliseconds instead of waiting out the shipped values.
///
/// `lock_path` is the file whose existence *is* the lock, and `timings` the
/// durations to run the loop at. `on_wait` runs at most one time, when the wait
/// reaches [`LockTimings::notice_after`]. This function prints nothing, so the
/// caller gives the notice there. Returns the guard that holds the lock until it
/// is dropped, or the reason the lock could not be taken.
fn acquire(
    lock_path: &Path,
    timings: LockTimings,
    on_wait: impl FnOnce(),
) -> Result<LockGuard, LockFailure> {
    let start = Instant::now();
    let mut on_wait = Some(on_wait);
    loop {
        match LockGuard::create(lock_path) {
            Ok(guard) => return Ok(guard),
            // Somebody else holds it. Fall through and wait.
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            // Not contention: a missing git directory, a read-only filesystem.
            // Waiting would never help, so this is reported straight away
            // rather than sat out as if somebody else held the lock.
            Err(err) => return Err(LockFailure::Unusable(err)),
        }

        // Reap a lock old enough to be a corpse rather than a run in
        // progress. A lock that vanishes under the stat is left to the next
        // pass: whoever held it has just let go, and nothing here is a corpse
        // to clear.
        //
        // The owner is read *first*, ahead of the staleness verdict, and
        // confirmed again inside the reap. Reading it afterwards would defeat
        // the whole check — a successor's token would be compared against
        // itself and match.
        let owner = lock_owner(lock_path);
        if let Ok(metadata) = fs::metadata(lock_path) {
            let abandoned = metadata
                .modified()
                .ok()
                // An mtime in the future yields no elapsed duration, and is
                // treated as "not stale" — the conservative answer, since
                // reaping a live lock lets two runs into one region.
                .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
                .is_some_and(|age| age > timings.stale_after);
            // Only a free path skips the backoff, whoever emptied it. A reap
            // that was refused has something live to wait on — a successor's
            // lock, or one this run cannot identify at all — rather than a
            // corpse to clear.
            if abandoned && reap_corpse(lock_path, owner.as_deref()) {
                continue;
            }
        }

        // Before the timeout check: one slow pass can reach both times, and a run
        // that gives up must also say that it waited.
        let waited = start.elapsed();
        if waited >= timings.notice_after {
            if let Some(notify) = on_wait.take() {
                notify();
            }
        }
        if waited > timings.wait_at_most {
            return Err(LockFailure::TimedOut);
        }
        thread::sleep(timings.retry_every);
    }
}

/// Runs `f` while holding the parent repository's merge lock, so concurrent
/// `swt merge` runs against one repository are serialized.
///
/// The lock is released when `f` returns, when it panics, and — via
/// [`release_all_held_locks`] — when the process exits from inside the region.
/// Contention is waited out with a one-second backoff for up to ten minutes; a
/// lock older than an hour is presumed abandoned and reaped, but only while it
/// is still demonstrably the same lock that was judged. A run that waits for 2 s
/// says so one time on stderr. Giving up writes
/// [`TIMEOUT_MESSAGE`] to stderr and exits, which is safe because it happens
/// while holding nothing.
///
/// # Nothing inside the locked region may exit the process
///
/// An exit skips the [`Drop`] that releases the lock, and the failure most
/// likely to tempt one — a rebase conflict — is the very case the region exists
/// to handle. A lock leaked there blocks every later merge in the repository
/// until the staleness reap an hour later. So the region must *return* its
/// outcome and let the caller exit out here, after the lock is gone.
/// [`git_must`](crate::git::git_must) is banned inside it for the same reason:
/// it exits on failure.
///
/// `repo_root` is the root of any worktree of the parent repository, and `f` the
/// work to perform under the lock. Returns whatever `f` returns.
pub fn with_parent_lock<T>(repo_root: &Path, f: impl FnOnce() -> T) -> T {
    with_repo_lock(&RepoLock::MERGE, repo_root, f)
}

/// Runs `f` while holding the worktree lock of a repository, so no two `swt`
/// runs change its worktrees at the same time.
///
/// Git has no lock of its own for this. Without one, a `git worktree add` that
/// starts while a different one makes its entry stops with `fatal: failed to
/// read … commondir` (issue #666). Every `swt create` of one repository takes
/// the same file, whichever worktree it runs in. A git that `swt` did not start
/// does not take it.
///
/// Keep `f` to the one change: a green check under this lock makes parallel runs
/// serial.
///
/// The release and the giving up are those of [`with_parent_lock`], and so is
/// the rule that nothing inside `f` may exit the process. The durations are
/// [`LockTimings::WORKTREES`].
///
/// `repo_root` is the root of any worktree of the repository, and `f` the change
/// to make under the lock. Returns whatever `f` returns.
pub fn with_worktree_lock<T>(repo_root: &Path, f: impl FnOnce() -> T) -> T {
    with_repo_lock(&RepoLock::WORKTREES, repo_root, f)
}

/// Runs `f` while holding the worktree lock if that lock comes free in time, and
/// without the lock if it does not. `f` is work that must go on in both cases: a
/// removal of a worktree, or a read of the worktrees.
///
/// A removal must not run while a different run adds a worktree: `git worktree
/// remove` and `git branch -D` read the incomplete entry too, and then they stop
/// and leave the worktree and the branch behind. But a removal is also the last
/// chance to remove them, so nothing about the lock may refuse it. A read of the
/// worktrees gives the answer of git, so the lock does not refuse it either.
/// After [`LockTimings::WORKTREES_BEST_EFFORT`], or when git cannot name the
/// shared git directory, `f` runs without the lock. It then has the small risk
/// that it had before this lock existed.
///
/// Unlike [`with_worktree_lock`], it never exits the process. The signal teardown
/// and the locked region of `swt merge` can thus call it. Its git query runs out
/// of reach of a Ctrl-C, as each git command of a teardown does.
///
/// `repo_root` is a directory in any worktree of the repository, but not in one
/// that `f` removes. Returns whatever `f` returns.
pub(crate) fn with_worktree_lock_if_free_in_time<T>(repo_root: &Path, f: impl FnOnce() -> T) -> T {
    let common_dir = run_git(GIT_COMMON_DIR_ARGS, Some(repo_root), true);
    let lock_path = common_dir.ok.then(|| {
        repo_root
            .join(common_dir.out.trim())
            .join(RepoLock::WORKTREES.file)
    });
    locked_if_free_in_time(lock_path.as_deref(), LockTimings::WORKTREES_BEST_EFFORT, f)
}

/// Runs `f` in every case: under the lock file at `lock_path` when it can be
/// taken at `timings`, and without it when it cannot, or when there is no path.
/// A run that waits for the lock for 2 s says so on stderr.
///
/// The half of [`with_worktree_lock_if_free_in_time`] that a test can drive
/// without a repository and without the shipped wait.
fn locked_if_free_in_time<T>(
    lock_path: Option<&Path>,
    timings: LockTimings,
    f: impl FnOnce() -> T,
) -> T {
    let _guard = lock_path.and_then(|path| {
        let notify = || {
            print_waiting_notice(RepoLock::WORKTREES.name, path, timings.wait_at_most);
        };
        acquire(path, timings, notify).ok()
    });
    f()
}

/// The one body behind [`with_parent_lock`] and [`with_worktree_lock`].
///
/// A run that waits for the lock for 2 s says so on stderr. Exits the process when
/// the lock cannot be taken, after it wrote the reason to stderr.
fn with_repo_lock<T>(lock: &RepoLock, repo_root: &Path, f: impl FnOnce() -> T) -> T {
    let lock_path = lock_path_or_exit(repo_root, lock);
    let notify = || print_waiting_notice(lock.name, &lock_path, lock.timings.wait_at_most);
    match acquire(&lock_path, lock.timings, notify) {
        Ok(_guard) => f(),
        // Reported by `acquire` rather than acted on there, so this exit happens
        // out here — holding nothing, with no region left to cut short.
        Err(failure) => {
            eprint!("{}", failure.message(lock, &lock_path));
            process::exit(LOCK_FAILURE_EXIT_STATUS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        acquire, held_locks, lock_owner, locked_if_free_in_time, LockFailure, LockTimings,
        RepoLock, LOCK_FILE, NOTICE_AFTER, REAP_INTERPOSER,
    };
    use crate::create::UniqueToken;
    use crate::teardown::serialize_at_risk;
    #[cfg(unix)]
    use crate::teardown::take_arming_witness;
    #[cfg(unix)]
    use gitscratch::testing::{child_ran, run_child_half};
    use std::fs::{self, File};
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use std::thread;
    use std::time::{Duration, Instant, SystemTime};
    use tempfile::TempDir;

    /// Runs `f` while holding the lock file at `lock_path`, which it takes at
    /// `timings` with [`acquire`] and no notice. Returns the value of `f`, or
    /// the reason the region never ran.
    fn locked<T>(
        lock_path: &Path,
        timings: LockTimings,
        f: impl FnOnce() -> T,
    ) -> Result<T, LockFailure> {
        let _guard = acquire(lock_path, timings, || ())?;
        Ok(f())
    }

    /// How long a contended acquisition is given before it is called a timeout.
    /// Generous enough to survive a loaded machine, short enough to fail fast.
    const TEST_TIMEOUT: Duration = Duration::from_millis(400);

    /// Backoff between attempts in tests — short enough that a waiter notices a
    /// release promptly, long enough not to spin.
    const TEST_BACKOFF: Duration = Duration::from_millis(5);

    /// A staleness window nothing in a test is old enough to fall past.
    const NEVER_STALE: Duration = Duration::from_secs(60 * 60);

    /// Timings for a test that expects to acquire, possibly after waiting.
    const FAST: LockTimings = LockTimings {
        stale_after: NEVER_STALE,
        // Mutual exclusion has to outlast the deliberate hold below on a loaded
        // machine; giving up early would fail the test for the wrong reason.
        wait_at_most: testwait::EVENT_BOUND,
        retry_every: TEST_BACKOFF,
        notice_after: NOTICE_AFTER,
    };

    /// How long the first holder stays inside its region. Long enough that a
    /// second acquisition running unserialized would visibly interleave.
    const HOLD: Duration = Duration::from_millis(150);

    /// Timings for a test about the staleness reap.
    ///
    /// The staleness window is deliberately *longer* than the wait: a lock
    /// stood up while a test runs has to stay a live lock for the rest of it,
    /// and a window shorter than the wait would let it age into a corpse and be
    /// reaped for a reason the test is not about.
    const REAPING: LockTimings = LockTimings {
        stale_after: Duration::from_secs(1),
        wait_at_most: TEST_TIMEOUT,
        retry_every: TEST_BACKOFF,
        notice_after: NOTICE_AFTER,
    };

    /// Timings for a reap test that has to resolve on its first pass.
    ///
    /// A zero wait means the acquisition loop tries exactly once: either the
    /// reap reports the path free and the immediate retry takes it, or the call
    /// gives up. That turns "how long did this take" into "which branch did it
    /// take", so the answer is a decision rather than a race against a clock.
    /// The staleness window is [`REAPING`]'s, for the reason given there.
    const ONE_PASS: LockTimings = LockTimings {
        stale_after: REAPING.stale_after,
        wait_at_most: Duration::ZERO,
        retry_every: TEST_BACKOFF,
        notice_after: NOTICE_AFTER,
    };

    /// How far back a fixture corpse's mtime is set — far past [`REAPING`]'s
    /// window, so it is reaped on the first pass and nothing about these tests
    /// depends on how long they take to run.
    const ABANDONED_FOR: Duration = Duration::from_secs(60);

    /// The token a fixture corpse carries, and the token a *different* run's
    /// lock carries. Two acquisitions are distinguishable exactly when the
    /// tokens in their lock files differ, so these must never be equal.
    const CORPSE_OWNER: &[u8] = b"corpse-run-token";
    const SUCCESSOR_OWNER: &[u8] = b"successor-run-token";

    /// What an older `swt` left in the lock file it created: nothing at all.
    const NO_OWNER: &[u8] = b"";

    /// Marks the child half of
    /// [`a_lock_whose_token_did_not_reach_the_disk_is_still_released`].
    #[cfg(unix)]
    const SHORT_WRITE_CHILD_MARKER: &str = "SWT_SHORT_TOKEN_WRITE_CHILD";

    /// The path of that test, which its child half runs alone.
    #[cfg(unix)]
    const SHORT_WRITE_TEST: &str =
        "lock::tests::a_lock_whose_token_did_not_reach_the_disk_is_still_released";

    /// The largest file that the child half can write. It is less than a token,
    /// and more than nothing, thus a part of the token reaches the disk.
    #[cfg(unix)]
    const SHORT_WRITE_BYTES: u64 = 4;

    /// How many times the test of the registry takes and releases its lock. Each
    /// turn gives the observer one more chance to read between two steps.
    const OBSERVED_TURNS: usize = 1_000;

    /// A private directory for one test's lock file.
    ///
    /// Every path comes from a fresh [`TempDir`], never a fixed name: two copies
    /// of this test binary run concurrently in this repository, and a shared
    /// lock path would have them contend for real.
    fn lock_dir() -> TempDir {
        tempfile::Builder::new()
            .prefix("swt-lock-")
            .tempdir()
            .expect("lock fixture temp dir")
    }

    /// Creates a lock file carrying `owner` and backdates its mtime by `age`,
    /// standing in for one a run that died left behind.
    ///
    /// The write comes first and the backdating last, because writing is itself
    /// what sets an mtime: the other order would leave the fixture brand new.
    fn aged_lock(path: &Path, owner: &[u8], age: Duration) {
        let mut file = File::create(path).expect("lock fixture");
        file.write_all(owner).expect("the lock fixture's owner");
        backdate(&file, age);
    }

    /// Sets the mtime of the open lock file to `age` before now.
    fn backdate(file: &File, age: Duration) {
        let when = SystemTime::now()
            .checked_sub(age)
            .expect("backdated mtime is after the epoch");
        file.set_modified(when).expect("backdate the lock fixture");
    }

    /// Runs `body` with `interposer` installed at the reap's interleaving
    /// point, then clears the slot so a later test on this thread cannot
    /// inherit it.
    fn with_reap_interposer<T>(interposer: impl FnMut() + 'static, body: impl FnOnce() -> T) -> T {
        REAP_INTERPOSER.with(|slot| *slot.borrow_mut() = Some(Box::new(interposer)));
        let outcome = body();
        REAP_INTERPOSER.with(|slot| *slot.borrow_mut() = None);
        outcome
    }

    // Every test below that actually *takes* a lock claims
    // `serialize_at_risk` first. A held lock is one of the two things the
    // signal teardown treats as at risk, the registry holding it is
    // process-global, and the tests that ask what is at risk — the arming
    // witness here and its twin in `teardown` — would otherwise read a
    // concurrent acquisition's lock as their own. Tests that only wait on
    // somebody else's lock register nothing and need no guard.
    #[test]
    fn a_free_lock_is_taken_for_the_region_and_dropped_after_it() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);

        let returned = locked(&lock, FAST, || {
            assert!(
                lock.exists(),
                "the lock file must exist for as long as the region runs"
            );
            "region value"
        })
        .expect("an uncontended lock must be acquired");

        assert_eq!(
            returned, "region value",
            "the region's value must come back"
        );
        assert!(!lock.exists(), "the lock outlived its region");
    }

    // The arming has to come *before* the lock is registered. The other order
    // leaves an instant in which the registry names a lock and no thread is
    // reading the signals that would release it — and a lock left behind blocks
    // every later run that takes it, until the reap. It is invisible after the
    // fact: both orders end with the handler installed and the lock registered.
    // So the question is asked from inside the arming, where the two orders give
    // different answers.
    #[cfg(unix)]
    #[test]
    fn the_signal_teardown_is_armed_before_the_lock_is_registered() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        // Any answer left by an earlier test on this thread would be read as this
        // one's.
        take_arming_witness();

        locked(&lock, FAST, || ()).expect("an uncontended lock must be acquired");

        assert_eq!(
            take_arming_witness(),
            Some(false),
            "the signal teardown was armed after the lock was registered, \
             leaving an instant in which swt held a lock nobody was watching"
        );
    }

    // The signal thread reads the registry at any instant, and it ends the
    // process with no cleanup when the registry is empty. A lock file that exists
    // while the registry does not name it thus stays behind. The observer models
    // that read. The test is one-sided: correct code never fails it, whatever the
    // load is, because the observer compares the two only while it holds the
    // borrow of the registry.
    #[test]
    fn the_registry_names_the_lock_for_exactly_as_long_as_its_file_exists() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        let done = AtomicBool::new(false);

        thread::scope(|scope| {
            let observer = scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    let registry = held_locks();
                    assert_eq!(
                        registry.get(&lock),
                        lock_owner(&lock).as_ref(),
                        "the registry and the lock file disagree"
                    );
                    drop(registry);
                    thread::yield_now();
                }
            });

            let turns = (0..OBSERVED_TURNS).try_for_each(|_| locked(&lock, FAST, || ()));
            // Before the result is unwrapped: a panic here with the flag unset
            // leaves the observer in its loop, and the scope then hangs.
            done.store(true, Ordering::SeqCst);
            turns.expect("an uncontended lock must be acquired");
            observer.join().expect("the observer of the registry");
        });
    }

    // A lock somebody else is still holding is not a corpse. Reaping it early is
    // the one failure that would silently hand two merges the same repository,
    // so a fresh lock has to be *waited* on — and the wait has to end in a
    // reported timeout rather than in an acquisition.
    #[test]
    fn a_fresh_lock_is_waited_on_and_the_wait_ends_in_a_reported_timeout() {
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        File::create(&lock).expect("held lock fixture");

        let timings = LockTimings {
            stale_after: NEVER_STALE,
            wait_at_most: TEST_TIMEOUT,
            retry_every: TEST_BACKOFF,
            notice_after: NOTICE_AFTER,
        };
        let ran = AtomicBool::new(false);
        let started = Instant::now();
        let result = locked(&lock, timings, || ran.store(true, Ordering::SeqCst));

        assert!(
            matches!(result, Err(LockFailure::TimedOut)),
            "a lock held by somebody else must be reported as a timeout, got {result:?}"
        );
        assert!(
            !ran.load(Ordering::SeqCst),
            "the region ran without holding the lock"
        );
        assert!(
            lock.exists(),
            "a fresh lock must never be reaped out from under its holder"
        );
        assert!(
            started.elapsed() >= TEST_TIMEOUT,
            "gave up after {:?}, before the wait was up",
            started.elapsed()
        );
    }

    // The other half: a lock nobody released because its owner died must not
    // block the repository forever.
    #[test]
    fn a_lock_older_than_the_staleness_window_is_reaped() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        aged_lock(&lock, CORPSE_OWNER, ABANDONED_FOR);

        let ran = locked(&lock, REAPING, || true).expect("a stale lock must be reaped");

        assert!(ran, "the region never ran");
        assert!(!lock.exists(), "the lock outlived its region");
    }

    // The reap can only tell a corpse from a successor if the lock file says
    // who created it, so every acquisition writes its own token in.
    #[test]
    fn the_lock_file_names_the_run_holding_it() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);

        let owner = locked(&lock, FAST, || fs::read(&lock).expect("read the held lock"))
            .expect("an uncontended lock must be acquired");

        assert!(
            !owner.is_empty(),
            "the lock file names no owner, so a reap cannot tell a corpse from a successor"
        );
    }

    // The race the owner token exists for. A corpse is judged stale, somebody
    // clears it, and a competitor wins the `O_EXCL` race for the freed path —
    // all before this run's unlink. Removing by path alone deletes that
    // successor's brand new, entirely legitimate lock and then takes the lock,
    // putting two merges inside one repository.
    #[test]
    fn a_corpse_replaced_by_a_live_lock_before_the_unlink_is_not_reaped() {
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        aged_lock(&lock, CORPSE_OWNER, ABANDONED_FOR);

        // The interleaving, made deterministic rather than raced for: the
        // successor's lock is stood up at exactly the point where the reap has
        // decided to delete and has not yet done so.
        let successor_lock = lock.clone();
        let mut already_replaced = false;
        let result = with_reap_interposer(
            move || {
                if already_replaced {
                    return;
                }
                already_replaced = true;
                fs::remove_file(&successor_lock).expect("clear the corpse");
                fs::write(&successor_lock, SUCCESSOR_OWNER).expect("the successor's lock");
            },
            || locked(&lock, REAPING, || "the region ran"),
        );

        assert!(
            matches!(result, Err(LockFailure::TimedOut)),
            "a live successor's lock was reaped and its region entered anyway, got {result:?}"
        );
        assert_eq!(
            fs::read(&lock).ok().as_deref(),
            Some(SUCCESSOR_OWNER),
            "the successor's lock at {} was deleted out from under it",
            lock.display()
        );
    }

    // The other way that race can land: a competing waiter clears the same
    // corpse and stands nothing up in its place, so the reap arrives to find the
    // path already free. That is the outcome this reap was after, whoever
    // performed the unlink, so the acquisition has to retry the freed path at
    // once rather than sit out a backoff on a lock that is no longer there.
    #[test]
    fn a_corpse_another_waiter_already_cleared_leaves_the_path_free() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        aged_lock(&lock, CORPSE_OWNER, ABANDONED_FOR);

        // The competitor's unlink, placed at exactly the point where this reap
        // has decided to delete and has not yet done so — and, unlike the
        // successor case above, leaving no replacement behind.
        let cleared_lock = lock.clone();
        let mut already_cleared = false;
        let result = with_reap_interposer(
            move || {
                if already_cleared {
                    return;
                }
                already_cleared = true;
                fs::remove_file(&cleared_lock).expect("the competing waiter's reap");
            },
            || locked(&lock, ONE_PASS, || "the region ran"),
        );

        assert!(
            matches!(result, Ok("the region ran")),
            "a path another waiter had already freed was waited on instead of taken, got {result:?}"
        );
        assert!(!lock.exists(), "the lock outlived its region");
    }

    // An older `swt` wrote nothing into the lock file it created, and one of
    // those left behind by a dead run still has to be reapable: "names no
    // owner" is an identity like any other, and it matches itself. Otherwise
    // upgrading `swt` would strand every repository holding an old corpse until
    // somebody deleted it by hand.
    #[test]
    fn a_corpse_from_an_older_swt_that_names_no_owner_is_still_reaped() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        aged_lock(&lock, NO_OWNER, ABANDONED_FOR);

        let ran = locked(&lock, REAPING, || true).expect("an old-format corpse must be reaped");

        assert!(ran, "the region never ran");
        assert!(!lock.exists(), "the lock outlived its region");
    }

    // A region that lasts longer than the staleness window loses its lock to a
    // waiter, which then creates its own file at the same path. The release of
    // the late holder must leave that file, else a third run starts beside the
    // waiter.
    #[test]
    fn a_successor_lock_survives_the_release_of_the_run_that_it_replaced() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);

        locked(&lock, FAST, || {
            // What a waiter does after the staleness window.
            fs::remove_file(&lock).expect("the reap of the waiter");
            fs::write(&lock, SUCCESSOR_OWNER).expect("the lock of the waiter");
        })
        .expect("an uncontended lock must be acquired");

        assert_eq!(
            fs::read(&lock).ok().as_deref(),
            Some(SUCCESSOR_OWNER),
            "the release removed the lock of a successor at {}",
            lock.display()
        );
    }

    // The add of `swt create` can last longer than the staleness window. A signal
    // then arrives after `hold_unverified_worktree` and before the guard drops.
    // The signal thread reaps the lock of its own process and takes a new one.
    // The guard of the main thread then drops, and it must leave the new lock.
    #[test]
    fn an_old_guard_leaves_a_newer_lock_of_the_same_process_in_place() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);

        let old = acquire(&lock, FAST, || ()).expect("an uncontended lock must be acquired");
        let file = File::options()
            .write(true)
            .open(&lock)
            .expect("open the held lock");
        backdate(&file, ABANDONED_FOR);
        // A token holds the process id and the time in milliseconds. Two tokens
        // of one process in one millisecond are thus equal. Wait until the clock
        // gives a different token.
        let earlier = UniqueToken::mint().to_string();
        while UniqueToken::mint().to_string() == earlier {
            thread::yield_now();
        }

        let new = acquire(&lock, REAPING, || ()).expect("a stale lock must be reaped");
        let new_owner = fs::read(&lock).expect("read the new lock");
        drop(old);

        assert_eq!(
            fs::read(&lock).ok().as_ref(),
            Some(&new_owner),
            "the old guard removed the newer lock at {}",
            lock.display()
        );
        // A copy, thus the borrow of the registry ends before a guard drops.
        let recorded = held_locks().get(&lock).cloned();
        assert_eq!(
            recorded,
            Some(new_owner),
            "the old guard removed the newer lock from the registry"
        );

        drop(new);

        assert!(!lock.exists(), "the newer lock outlived its guard");
        let recorded = held_locks().get(&lock).cloned();
        assert_eq!(recorded, None, "the registry still names a released lock");
    }

    // A write of the token can fail, for example on a full disk. The file then
    // does not hold the token that the run made, but the lock is still the lock
    // of that run. The limit on the size of a file is a property of the process,
    // thus a child half holds the test.
    #[cfg(unix)]
    #[test]
    fn a_lock_whose_token_did_not_reach_the_disk_is_still_released() {
        if std::env::var_os(SHORT_WRITE_CHILD_MARKER).is_some() {
            assert_a_lock_with_a_short_token_is_released();
            child_ran();
            return;
        }

        let outcome = run_child_half(SHORT_WRITE_TEST, |child| {
            child.env(SHORT_WRITE_CHILD_MARKER, "1");
            let limit = libc::rlimit {
                rlim_cur: SHORT_WRITE_BYTES,
                rlim_max: SHORT_WRITE_BYTES,
            };
            // SAFETY: the closure runs in the child between the fork and the
            // exec. It calls `setrlimit` and `signal`, each a wrapper of one
            // system call, and reads `errno` when one fails. It allocates
            // nothing, and it takes no lock.
            unsafe {
                child.pre_exec(move || {
                    if libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) != 0
                        || libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        });
        if let Err(report) = outcome {
            panic!("{report}");
        }
    }

    /// The child half: takes and releases a lock in a process that cannot write
    /// a whole token.
    #[cfg(unix)]
    fn assert_a_lock_with_a_short_token_is_released() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);

        let held = locked(&lock, FAST, || fs::read(&lock).expect("read the held lock"))
            .expect("an uncontended lock must be acquired");

        assert!(
            held.len() as u64 <= SHORT_WRITE_BYTES,
            "fixture precondition: the write of the token must fail, got {held:?}"
        );
        assert!(
            !lock.exists(),
            "the run did not release its own lock at {}",
            lock.display()
        );
    }

    // Never remove a file whose owner cannot be established at all. Such a lock
    // is waited out and reported instead — bounded by the timeout, so it is a
    // report rather than a deadlock — rather than deleted on the strength of an
    // mtime that says nothing about which file it belongs to.
    #[cfg(unix)]
    #[test]
    fn a_corpse_whose_owner_cannot_be_read_is_reported_rather_than_reaped() {
        use std::os::unix::fs::PermissionsExt;

        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        aged_lock(&lock, CORPSE_OWNER, ABANDONED_FOR);
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o000))
            .expect("make the lock fixture unreadable");
        if fs::read(&lock).is_ok() {
            // Root reads a mode 0 file regardless, which would make this an
            // ordinary readable corpse and pin nothing at all.
            return;
        }

        let result = locked(&lock, REAPING, || "the region ran");

        assert!(
            matches!(result, Err(LockFailure::TimedOut)),
            "a lock whose owner could not be read was reaped anyway, got {result:?}"
        );
        assert!(
            lock.exists(),
            "an unidentifiable lock at {} was removed",
            lock.display()
        );
    }

    // "Gone" and "unreadable" are one answer to the read before the staleness
    // verdict and two answers to the confirmation read inside the reap, so the
    // narrower case has to be pinned where it actually arises: a corpse that was
    // readable when it was identified and is not readable by the time the reap
    // confirms it. The test above cannot reach here — an already-unreadable lock
    // is refused before the confirmation read is ever made — and without this
    // one, treating an unreadable file as a confirmed match would unlink it and
    // pass every other test in the module.
    #[cfg(unix)]
    #[test]
    fn a_corpse_that_stops_being_readable_before_the_confirmation_is_not_reaped() {
        use std::os::unix::fs::PermissionsExt;

        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        aged_lock(&lock, CORPSE_OWNER, ABANDONED_FOR);
        // Whether hiding the file hides anything is settled up front, since the
        // interposer below has no way to abandon the test from inside the reap.
        // Root reads a mode 0 file regardless, which would leave this pinning an
        // ordinary readable corpse. Mode changes leave the backdated mtime
        // alone, so the fixture is still a corpse afterwards.
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o000))
            .expect("make the lock fixture unreadable");
        let readable_anyway = fs::read(&lock).is_ok();
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o600))
            .expect("restore the lock fixture");
        if readable_anyway {
            return;
        }

        let hidden_lock = lock.clone();
        let mut already_hidden = false;
        let result = with_reap_interposer(
            move || {
                if already_hidden {
                    return;
                }
                already_hidden = true;
                fs::set_permissions(&hidden_lock, fs::Permissions::from_mode(0o000))
                    .expect("hide the corpse from the confirmation read");
            },
            || locked(&lock, REAPING, || "the region ran"),
        );

        assert!(
            matches!(result, Err(LockFailure::TimedOut)),
            "a lock that could not be confirmed was reaped anyway, got {result:?}"
        );
        assert!(
            lock.exists(),
            "an unconfirmable lock at {} was removed",
            lock.display()
        );
    }

    // Real mutual exclusion, not merely a file that appears and disappears: the
    // second region must not start until the first has finished. Unserialized,
    // the log would read first-in, second-in, second-out, first-out.
    #[test]
    fn a_second_acquisition_waits_until_the_first_releases() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        let log: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
        let first_is_inside = AtomicBool::new(false);
        let note = |event: &'static str| log.lock().expect("event log").push(event);

        thread::scope(|scope| {
            let first = scope.spawn(|| {
                locked(&lock, FAST, || {
                    note("first in");
                    first_is_inside.store(true, Ordering::SeqCst);
                    thread::sleep(HOLD);
                    note("first out");
                })
                .expect("the first acquisition is uncontended")
            });

            // Contend only once the first holder is demonstrably inside, so the
            // test pins waiting rather than a race it happened to win.
            while !first_is_inside.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }

            let second = scope.spawn(|| {
                locked(&lock, FAST, || {
                    note("second in");
                    note("second out");
                })
                .expect("the second acquisition must succeed once the first releases")
            });

            first.join().expect("first thread");
            second.join().expect("second thread");
        });

        assert_eq!(
            *log.lock().expect("event log"),
            vec!["first in", "first out", "second in", "second out"],
            "the two regions interleaved, so nothing was actually excluded"
        );
        assert!(!lock.exists(), "the lock outlived both regions");
    }

    // A removal takes the lock when it can. Without this, "it runs in every case"
    // is also true for a removal that never looks at the lock.
    #[test]
    fn a_removal_holds_a_free_lock_for_as_long_as_it_runs() {
        let _serial = serialize_at_risk();
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);

        let held_inside = locked_if_free_in_time(Some(&lock), ONE_PASS, || lock.exists());

        assert!(held_inside, "the removal ran without the free lock");
        assert!(!lock.exists(), "the lock outlived the removal");
    }

    // A removal is the last chance to remove a worktree that nobody agreed to
    // keep, so a lock that does not come free must not stop it. The lock belongs
    // to a different run, so it must stay.
    #[test]
    fn a_removal_runs_without_a_lock_that_does_not_come_free() {
        let dir = lock_dir();
        let lock = dir.path().join(LOCK_FILE);
        fs::write(&lock, SUCCESSOR_OWNER).expect("the lock of a different run");

        let ran = locked_if_free_in_time(Some(&lock), ONE_PASS, || true);

        assert!(ran, "a lock that a different run holds stopped the removal");
        assert_eq!(
            fs::read(&lock).ok().as_deref(),
            Some(SUCCESSOR_OWNER),
            "the removal took the lock of a different run away"
        );
    }

    // The same rule when git cannot name the shared git directory, for example
    // because the parent worktree is gone.
    #[test]
    fn a_removal_runs_when_there_is_no_lock_file_to_take() {
        assert!(
            locked_if_free_in_time(None, ONE_PASS, || true),
            "a removal with no lock file to take did not run"
        );
    }

    // A run that a SIGKILL stops under the worktree lock leaves the file behind.
    // The next `swt create` must outlast the staleness window and reap the file.
    // With a shorter wait it gives up first, and each create fails until then.
    #[test]
    fn a_create_waits_longer_than_an_abandoned_worktree_lock_stays() {
        let timings = RepoLock::WORKTREES.timings;
        assert!(
            timings.wait_at_most > timings.stale_after,
            "a create gives up after {:?}, before the reap at {:?}",
            timings.wait_at_most,
            timings.stale_after
        );
    }

    // The user can act on the timeout only when the message gives the command. A
    // person pastes that command into a shell, so the path must be one word.
    #[test]
    fn a_worktree_lock_timeout_names_the_command_that_removes_the_file() {
        let message = LockFailure::TimedOut.message(
            &RepoLock::WORKTREES,
            Path::new("/repos/it's mine/.git/swt-worktrees.lock"),
        );
        assert!(
            message.contains("\n  rm -f '/repos/it'\\''s mine/.git/swt-worktrees.lock'\n"),
            "no command that a person can paste, got: {message}"
        );
    }

    // A lock file cannot be created where there is no directory to create it in,
    // and no amount of waiting will change that — so it is reported straight
    // away rather than waited out as if somebody else held it.
    #[test]
    fn a_lock_that_cannot_be_created_is_reported_without_waiting() {
        let dir = lock_dir();
        let lock: PathBuf = dir.path().join("no-such-directory").join(LOCK_FILE);

        let timings = LockTimings {
            stale_after: NEVER_STALE,
            wait_at_most: testwait::PARTNER_LIFE,
            retry_every: TEST_BACKOFF,
            notice_after: NOTICE_AFTER,
        };
        let started = Instant::now();
        let result = locked(&lock, timings, || unreachable!("the region must not run"));

        assert!(
            matches!(result, Err(LockFailure::Unusable(_))),
            "an uncreatable lock is not contention, got {result:?}"
        );
        assert!(
            started.elapsed() < testwait::EVENT_BOUND,
            "an uncreatable lock must not be waited out"
        );
    }

    /// Calls [`acquire`] on a lock that a different run holds until the call
    /// times out at `timings`. Returns how many times `on_wait` ran.
    fn notices_of_a_wait(timings: LockTimings) -> usize {
        let dir = TempDir::new().expect("temp dir");
        let lock = dir.path().join(LOCK_FILE);
        fs::write(&lock, "a different run").expect("lock file");

        let mut notices = 0;
        let result = acquire(&lock, timings, || notices += 1);

        assert!(matches!(result, Err(LockFailure::TimedOut)));
        notices
    }

    #[test]
    fn a_short_wait_gives_no_notice() {
        let timings = LockTimings {
            wait_at_most: TEST_TIMEOUT,
            notice_after: testwait::PARTNER_LIFE,
            ..FAST
        };
        assert_eq!(notices_of_a_wait(timings), 0);
    }

    // The loop makes many passes after the notice is due, and only the first one
    // gives it.
    #[test]
    fn a_long_wait_gives_one_notice() {
        let timings = LockTimings {
            wait_at_most: TEST_TIMEOUT,
            notice_after: Duration::ZERO,
            ..FAST
        };
        assert_eq!(notices_of_a_wait(timings), 1);
    }

    // One pass can take longer than the whole wait on a loaded machine. The wait
    // of zero is such a pass on each machine.
    #[test]
    fn a_wait_that_ends_in_its_first_pass_gives_a_notice_that_is_due() {
        let timings = LockTimings {
            wait_at_most: Duration::ZERO,
            notice_after: Duration::ZERO,
            ..FAST
        };
        assert_eq!(notices_of_a_wait(timings), 1);
    }
}
