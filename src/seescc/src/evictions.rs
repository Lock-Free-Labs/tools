//! The count of the entries that sccache removed from its full local cache.
//!
//! sccache deletes the oldest entries when its cache is full, and it keeps no count
//! of them. This module calculates the count. It takes each write as a new entry, and
//! each forced recache as the replacement of an entry. Thus, from one point in time to
//! a later one:
//!
//! ```text
//! evictions = more cache_writes - more forced_recaches - more entry files
//! ```
//!
//! sccache gives the first two numbers at each poll. The third one needs a walk of
//! the cache directory, which can be slow. [`EvictionCounter`] thus decides when a walk
//! starts, and its owner runs [`count_entries`] on a different thread.
//!
//! # The errors of the measurement
//!
//! A build writes entries while seescc counts, thus the two sources do not agree
//! exactly. [`EvictionCounter`] puts these errors on the low side, because a false
//! eviction in a cache with free space tells the user something wrong:
//!
//! - sccache writes the file of an entry first, and counts the write after that. A
//!   later walk is thus compared with the counters from before it. Each write that
//!   these counters hold has its file on the disk.
//! - The first walk is compared with the `cache_writes` from after it. Each entry that
//!   this walk found is then in the counters already, and it cannot look like an
//!   eviction later.
//! - The first walk is compared with the `forced_recaches` from before it, because
//!   sccache counts a recache before its write. Only a recache whose write takes longer
//!   than the whole first walk can look like an eviction later.
//! - The calculated value can still go down by a small amount, when a walk finds
//!   entries that no poll counted yet. The count then keeps its last value.
//!
//! The formula itself has three limits. A file that a person deletes looks like an
//! eviction. So does a write that replaces an entry and is not a forced recache, for
//! example when two builds miss the same entry at the same time. A forced recache of an
//! entry that is not in the cache adds an entry, and it thus hides one eviction.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use walkdir::WalkDir;

use crate::stats::Stats;

/// The shortest pause from the end of one walk of the cache directory to the start of
/// the next one. The first walk of a new count does not wait for it.
///
/// A walk of 17,016 files took approximately 90 ms, thus a walk at each poll costs too
/// much.
pub(crate) const WALK_INTERVAL: Duration = Duration::from_secs(10);

/// Calculates how many entries sccache removed from its full local cache.
///
/// The [module documentation](self) gives the formula and its error.
///
/// Give each poll to [`observe`](Self::observe), and give the result of each walk to
/// [`finish_walk`](Self::finish_walk). The counter reads no clock and no disk, and at
/// most one of its walks runs at a time.
pub(crate) struct EvictionCounter {
    /// The pause between two walks.
    interval: Duration,
    /// Starts a walk of the directory that it gets, and does not wait for its end.
    start_walk: Box<dyn FnMut(PathBuf)>,
    /// The server of the last poll, or `None` when that poll gave no directory.
    server: Option<Server>,
    /// The count for this server, or `None` until its first walk ended.
    count: Option<Count>,
    /// The state of the walk.
    walk: Walk,
}

/// What one poll tells about the sccache server.
#[derive(Clone)]
struct Server {
    /// The directory of its cache.
    directory: PathBuf,
    /// Its counters.
    counters: Counters,
}

/// The counters of one poll that the calculation and the search for a restart need.
#[derive(Clone, Copy)]
struct Counters {
    compile_requests: u64,
    cache_writes: u64,
    forced_recaches: u64,
}

/// The evictions of one run of the server.
struct Count {
    /// The counters that the calculation starts from. `forced_recaches` is from before
    /// the first walk, and the others are from after it.
    counters: Counters,
    /// The entries at the start of the count.
    entries: u64,
    /// The largest value that the calculation gave.
    evictions: u64,
}

/// The state of the walk of the cache directory.
#[derive(Clone, Copy)]
enum Walk {
    /// No walk runs. The next one starts at the first poll that is one pause or more
    /// after `last_end`, or at the next poll when there is no `last_end`.
    Idle { last_end: Option<Instant> },
    /// A walk runs. It started when the counters were at `before`.
    Running { before: Counters },
    /// A walk runs for a server that is gone. Its result has no use.
    Abandoned,
    /// A walk ended, and no poll came after it.
    Ended {
        before: Counters,
        entries: Option<u64>,
    },
}

impl Counters {
    /// The counters of `stats`.
    fn of(stats: &Stats) -> Self {
        Self {
            compile_requests: stats.stats.compile_requests,
            cache_writes: stats.stats.cache_writes,
            forced_recaches: stats.stats.forced_recaches,
        }
    }

    /// Tells if the server started again after `earlier`, or if a person set its
    /// counters to zero. No other event decreases a counter.
    fn restarted_since(self, earlier: Self) -> bool {
        self.compile_requests < earlier.compile_requests
            || self.cache_writes < earlier.cache_writes
            || self.forced_recaches < earlier.forced_recaches
    }
}

impl Server {
    /// Tells if this poll and the `earlier` one saw the same run of the same server.
    fn continues(&self, earlier: &Self) -> bool {
        self.directory == earlier.directory && !self.counters.restarted_since(earlier.counters)
    }
}

impl Count {
    /// Calculates the evictions from the start of the count to a walk that found
    /// `entries` when the counters were at `counters`.
    ///
    /// A value below the last one is an error of the measurement, and the count then
    /// keeps the last one. The integers are `i128`, thus no input causes an overflow.
    fn update(&mut self, counters: Counters, entries: u64) {
        let increase = |now: u64, start: u64| i128::from(now) - i128::from(start);
        let evictions = increase(counters.cache_writes, self.counters.cache_writes)
            - increase(counters.forced_recaches, self.counters.forced_recaches)
            - increase(entries, self.entries);
        let evictions = u64::try_from(evictions.max(0)).unwrap_or(u64::MAX);
        self.evictions = self.evictions.max(evictions);
    }
}

impl EvictionCounter {
    /// Makes a counter that knows nothing, with a pause of `interval` between two
    /// walks.
    ///
    /// `start_walk` must start a walk of the directory that it gets and return at
    /// once. The owner gives the result to [`finish_walk`](Self::finish_walk), also
    /// when the walk did not start.
    pub(crate) fn new(interval: Duration, start_walk: impl FnMut(PathBuf) + 'static) -> Self {
        Self {
            interval,
            start_walk: Box::new(start_walk),
            server: None,
            count: None,
            walk: Walk::Idle { last_end: None },
        }
    }

    /// Takes the result of one poll at `at`, and gives the count of evictions.
    ///
    /// The count starts at 0 when the first walk of a server ends. It is `None` before
    /// that, and also when the cache has no directory on this machine. A server that
    /// started again gets a new count, and its first walk does not wait for the pause.
    ///
    /// This function starts a walk when it is time for one.
    pub(crate) fn observe(&mut self, stats: &Stats, at: Instant) -> Option<u64> {
        let server = stats.local_cache_directory().map(|directory| Server {
            directory,
            counters: Counters::of(stats),
        });
        let is_same_server = matches!(
            (&server, &self.server),
            (Some(server), Some(earlier)) if server.continues(earlier)
        );
        if !is_same_server {
            self.forget_server();
        }
        self.server.clone_from(&server);
        let Server {
            directory,
            counters,
        } = server?;

        if let Walk::Ended { before, entries } = self.walk {
            self.walk = Walk::Idle { last_end: Some(at) };
            match (entries, &mut self.count) {
                (None, _) => {}
                (Some(entries), Some(count)) => count.update(before, entries),
                (Some(entries), None) => {
                    self.count = Some(Count {
                        counters: Counters {
                            forced_recaches: before.forced_recaches,
                            ..counters
                        },
                        entries,
                        evictions: 0,
                    });
                }
            }
        }
        if let Walk::Idle { last_end } = self.walk {
            let is_due =
                last_end.is_none_or(|end| at.saturating_duration_since(end) >= self.interval);
            if is_due {
                self.walk = Walk::Running { before: counters };
                (self.start_walk)(directory);
            }
        }
        self.count.as_ref().map(|count| count.evictions)
    }

    /// Takes the result of the walk that this counter started: the count of the
    /// entries, or `None` when the walk failed.
    ///
    /// The next [`observe`](Self::observe) uses the result, thus poll soon after this
    /// call. A failed walk changes no count.
    pub(crate) fn finish_walk(&mut self, entries: Option<u64>) {
        self.walk = match self.walk {
            Walk::Running { before } => Walk::Ended { before, entries },
            Walk::Abandoned => Walk::Idle { last_end: None },
            other @ (Walk::Idle { .. } | Walk::Ended { .. }) => other,
        };
    }

    /// Removes each number of the last server, and the result of its walk.
    fn forget_server(&mut self) {
        self.count = None;
        self.walk = match self.walk {
            Walk::Running { .. } | Walk::Abandoned => Walk::Abandoned,
            Walk::Idle { .. } | Walk::Ended { .. } => Walk::Idle { last_end: None },
        };
    }
}

/// The directories that hold the entries. Each one has the first character of the
/// keys of its entries as its name.
const ENTRY_DIRECTORIES: [&str; 16] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f",
];

/// Counts the entry files of the sccache cache in `directory`.
///
/// The count holds each file below [`ENTRY_DIRECTORIES`], at each depth, because the
/// depth changes with the version of sccache. It leaves out `preprocessor`, which is a
/// second cache with a limit of its own, and the temporary files at the root.
///
/// A file that sccache removes during the walk is not an error.
///
/// # Errors
/// Returns an error when a directory cannot be read, also when `directory` does not
/// exist. Such a count is too small, and each missing entry then looks like an
/// eviction.
pub(crate) fn count_entries(directory: &Path) -> io::Result<u64> {
    // An entry directory that does not exist is empty, but a cache directory that
    // does not exist is not an empty cache.
    fs::read_dir(directory)?;
    let mut entries = 0;
    for name in ENTRY_DIRECTORIES {
        for found in WalkDir::new(directory.join(name)) {
            match found.map_err(io::Error::from) {
                Ok(found) if found.file_type().is_file() => entries += 1,
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// The cache directory of the tests of the counter. No test reads it.
    const CACHE: &str = "/cache";

    /// A location with no directory on this machine.
    const REMOTE: &str = "Redis: redis://localhost";

    /// The location that sccache gives for a cache in `directory`.
    fn local(directory: &str) -> String {
        format!("Local disk: {directory:?}")
    }

    /// One counter, the walks that it started, and a clock that the test moves.
    struct Bench {
        counter: EvictionCounter,
        walks: Rc<RefCell<Vec<PathBuf>>>,
        now: Instant,
        location: String,
    }

    impl Bench {
        fn new() -> Self {
            let walks = Rc::new(RefCell::new(Vec::new()));
            let started = Rc::clone(&walks);
            Self {
                counter: EvictionCounter::new(WALK_INTERVAL, move |directory| {
                    started.borrow_mut().push(directory);
                }),
                walks,
                now: Instant::now(),
                location: local(CACHE),
            }
        }

        /// One poll that sees `writes` and `recaches`.
        fn poll(&mut self, writes: u64, recaches: u64) -> Option<u64> {
            let mut stats = Stats {
                cache_location: self.location.clone(),
                ..Stats::default()
            };
            stats.stats.compile_requests = writes;
            stats.stats.cache_writes = writes;
            stats.stats.forced_recaches = recaches;
            self.counter.observe(&stats, self.now)
        }

        /// How many walks the counter started until now.
        fn walks(&self) -> usize {
            self.walks.borrow().len()
        }

        /// One full round at the usual pace: the pause passes, a poll starts a walk,
        /// the walk counts `entries`, and the next poll takes that count. Both polls
        /// see the same counters.
        fn round(&mut self, writes: u64, recaches: u64, entries: u64) -> Option<u64> {
            self.now += WALK_INTERVAL;
            let walks = self.walks();
            self.poll(writes, recaches);
            assert_eq!(self.walks(), walks + 1, "the round must start one walk");
            self.counter.finish_walk(Some(entries));
            self.poll(writes, recaches)
        }
    }

    #[test]
    fn no_count_exists_before_the_first_walk_ends() {
        let mut bench = Bench::new();
        assert_eq!(bench.poll(100, 0), None);
        assert_eq!(*bench.walks.borrow(), [PathBuf::from(CACHE)]);
        assert_eq!(bench.poll(100, 0), None);

        bench.counter.finish_walk(Some(50));
        assert_eq!(bench.poll(100, 0), Some(0), "the count starts at the walk");
    }

    #[test]
    fn a_write_that_adds_no_entry_is_an_eviction_and_a_forced_recache_is_not() {
        let mut bench = Bench::new();
        assert_eq!(bench.round(100, 7, 50), Some(0));
        // Ten writes: two replaced their entry, and five more entries exist.
        assert_eq!(bench.round(110, 9, 55), Some(3));
        // The cache is full: each of 20 writes pushed one entry out.
        assert_eq!(bench.round(130, 9, 55), Some(23));
        // No write, and four files are gone.
        assert_eq!(bench.round(130, 9, 51), Some(27));
    }

    #[test]
    fn the_walk_has_its_own_pace_and_never_runs_two_times() {
        let mut bench = Bench::new();
        bench.poll(100, 0);
        // A slow walk: no poll starts a second one.
        bench.now += WALK_INTERVAL * 5;
        bench.poll(100, 0);
        assert_eq!(bench.walks(), 1);

        // The pause starts at the end of the walk, and not at its start.
        bench.counter.finish_walk(Some(50));
        bench.poll(100, 0);
        bench.now += WALK_INTERVAL - Duration::from_millis(1);
        bench.poll(100, 0);
        assert_eq!(bench.walks(), 1);
        bench.now += Duration::from_millis(1);
        bench.poll(100, 0);
        assert_eq!(bench.walks(), 2);
    }

    /// Each walk counts some writes that its poll did not see yet, thus the raw value
    /// goes down and up again.
    #[test]
    fn a_small_decrease_of_the_raw_value_is_not_an_eviction() {
        let mut bench = Bench::new();
        assert_eq!(bench.round(100, 0, 50), Some(0));
        assert_eq!(bench.round(110, 0, 55), Some(5));
        assert_eq!(bench.round(112, 0, 58), Some(5), "the raw value is 4");
        assert_eq!(bench.round(113, 0, 58), Some(5), "the raw value is 5");
        assert_eq!(bench.round(114, 0, 58), Some(6), "the raw value is 6");
    }

    /// The first walk counts three writes that its poll did not see. They are not
    /// evictions when the next poll sees them.
    #[test]
    fn a_write_during_the_first_walk_is_not_an_eviction() {
        let mut bench = Bench::new();
        bench.poll(100, 0);
        bench.counter.finish_walk(Some(53));
        assert_eq!(bench.poll(103, 0), Some(0));
        assert_eq!(bench.round(103, 0, 53), Some(0));
        assert_eq!(bench.round(105, 0, 53), Some(2));
    }

    /// sccache counts a forced recache when its compile ends, and counts its write later.
    #[test]
    fn a_recache_in_flight_at_the_first_walk_is_not_an_eviction() {
        let mut bench = Bench::new();
        bench.poll(100, 7);
        bench.counter.finish_walk(Some(50));
        assert_eq!(bench.poll(100, 11), Some(0), "four writes did not end");
        assert_eq!(bench.round(104, 11, 50), Some(0), "the four writes ended");
    }

    #[test]
    fn a_restart_of_the_server_starts_a_new_count_at_once() {
        let mut bench = Bench::new();
        assert_eq!(bench.round(100, 0, 50), Some(0));
        assert_eq!(bench.round(120, 0, 50), Some(20));
        let walks = bench.walks();

        // The counters are at zero again. The count of the old server is gone, and
        // the pause of the walk does not apply.
        assert_eq!(bench.poll(3, 0), None);
        assert_eq!(bench.walks(), walks + 1);
        bench.counter.finish_walk(Some(40));
        assert_eq!(bench.poll(3, 0), Some(0), "a new baseline");
        assert_eq!(bench.round(8, 0, 45), Some(0));
        assert_eq!(bench.round(10, 0, 45), Some(2));
    }

    /// Each of the three counters shows a restart, because a server can do some work
    /// before the next poll sees it.
    #[test]
    fn a_decrease_of_one_counter_is_a_restart() {
        for counter in [0, 1, 2] {
            let stats = |lower: u64| {
                let mut stats = Stats {
                    cache_location: local(CACHE),
                    ..Stats::default()
                };
                let mut values = [100; 3];
                values[counter] -= lower;
                [
                    stats.stats.compile_requests,
                    stats.stats.cache_writes,
                    stats.stats.forced_recaches,
                ] = values;
                stats
            };
            let mut bench = Bench::new();
            bench.counter.observe(&stats(0), bench.now);
            bench.counter.finish_walk(Some(50));
            assert_eq!(bench.counter.observe(&stats(0), bench.now), Some(0));
            assert_eq!(bench.counter.observe(&stats(1), bench.now), None);
        }
    }

    #[test]
    fn a_walk_from_before_a_restart_gives_no_count() {
        let mut bench = Bench::new();
        assert_eq!(bench.round(100, 0, 50), Some(0));
        bench.now += WALK_INTERVAL;
        bench.poll(100, 0);
        let walks = bench.walks();

        assert_eq!(bench.poll(0, 0), None, "the server started again");
        assert_eq!(bench.walks(), walks, "the old walk still runs");
        bench.counter.finish_walk(Some(9));
        assert_eq!(bench.poll(0, 0), None, "the old walk gives no baseline");
        assert_eq!(bench.walks(), walks + 1, "the new walk does not wait");
        bench.counter.finish_walk(Some(50));
        assert_eq!(bench.poll(0, 0), Some(0));
    }

    #[test]
    fn a_cache_that_is_not_on_the_local_disk_has_no_count_and_no_walk() {
        for location in [REMOTE, "", "some new form"] {
            let mut bench = Bench::new();
            bench.location = location.to_string();
            for writes in [100, 110, 120] {
                assert_eq!(bench.poll(writes, 0), None, "{location}");
                bench.now += WALK_INTERVAL;
            }
            assert_eq!(bench.walks(), 0, "{location}");
        }
    }

    #[test]
    fn a_move_of_the_cache_starts_a_new_count() {
        let mut bench = Bench::new();
        assert_eq!(bench.round(100, 0, 50), Some(0));
        assert_eq!(bench.round(120, 0, 50), Some(20));

        bench.location = REMOTE.to_string();
        assert_eq!(bench.poll(120, 0), None);

        bench.location = local("/other");
        assert_eq!(bench.poll(120, 0), None);
        assert_eq!(bench.walks.borrow().last(), Some(&PathBuf::from("/other")));
        bench.counter.finish_walk(Some(5));
        assert_eq!(bench.poll(120, 0), Some(0));

        bench.location = local(CACHE);
        assert_eq!(bench.poll(120, 0), None);
    }

    #[test]
    fn a_failed_walk_keeps_the_last_count_and_waits_for_the_pause() {
        let mut bench = Bench::new();
        bench.poll(100, 0);
        bench.counter.finish_walk(None);
        assert_eq!(bench.poll(100, 0), None, "no walk gave a baseline");
        assert_eq!(bench.walks(), 1, "the next walk waits for the pause");

        assert_eq!(bench.round(100, 0, 50), Some(0));
        assert_eq!(bench.round(104, 0, 50), Some(4));
        bench.now += WALK_INTERVAL;
        bench.poll(110, 0);
        bench.counter.finish_walk(None);
        assert_eq!(bench.poll(110, 0), Some(4));
        assert_eq!(bench.round(110, 0, 50), Some(10), "no eviction is lost");
    }

    #[test]
    fn the_largest_numbers_cause_no_panic() {
        let mut bench = Bench::new();
        assert_eq!(bench.round(0, 0, u64::MAX), Some(0));
        assert_eq!(bench.round(u64::MAX, 0, 0), Some(u64::MAX));
        assert_eq!(bench.round(u64::MAX, u64::MAX, u64::MAX), Some(u64::MAX));
    }

    /// Writes one file at `path` in `cache`, with its directories.
    fn write_file(cache: &Path, path: &str) {
        let path = cache.join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("make the directory");
        fs::write(path, "entry").expect("write the file");
    }

    #[test]
    fn the_count_holds_the_files_of_each_hexadecimal_directory() {
        let cache = tempfile::tempdir().expect("tempdir");
        for (index, first) in "0123456789abcdef".chars().enumerate() {
            // sccache 0.20 puts an entry two directories deep, and 0.23 three.
            write_file(cache.path(), &format!("{first}/0/{first}0aa"));
            write_file(cache.path(), &format!("{first}/0/1/{first}01b"));
            let expected = u64::try_from(index * 2 + 2).expect("a small number");
            assert_eq!(count_entries(cache.path()).expect("a count"), expected);
        }
    }

    /// `preprocessor` is a cache of its own, and sccache writes a new entry at the
    /// root before it moves the entry to its directory.
    #[test]
    fn the_count_leaves_out_each_file_that_is_not_an_entry() {
        let cache = tempfile::tempdir().expect("tempdir");
        write_file(cache.path(), "a/b/abcd");
        for other in [
            "preprocessor/a/b/abcd",
            "preprocessor/a/b/c/abcd",
            ".sccachetmp123",
            "CACHEDIR.TAG",
            "g/h/ghij",
            "ab/abcd",
        ] {
            write_file(cache.path(), other);
        }
        fs::create_dir_all(cache.path().join("c/d")).expect("make an empty directory");
        assert_eq!(count_entries(cache.path()).expect("a count"), 1);
    }

    #[test]
    fn an_empty_cache_has_no_entries() {
        let cache = tempfile::tempdir().expect("tempdir");
        assert_eq!(count_entries(cache.path()).expect("a count"), 0);
    }

    /// The server can run where seescc does not see its disk. A count of 0 then
    /// makes each write look like an eviction.
    #[test]
    fn a_cache_directory_that_does_not_exist_has_no_count() {
        let parent = tempfile::tempdir().expect("tempdir");
        let error = count_entries(&parent.path().join("absent")).expect_err("no count");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    /// A count that lacks a part of the entries also looks like evictions.
    #[cfg(unix)]
    #[test]
    fn an_entry_directory_that_cannot_be_read_gives_no_count() {
        use std::os::unix::fs::symlink;

        let cache = tempfile::tempdir().expect("tempdir");
        write_file(cache.path(), "a/b/abcd");
        // A link to itself fails with an error that is not `NotFound`, also for the
        // root user, who can read a directory of each mode.
        let entry_directory = cache.path().join("c");
        symlink(&entry_directory, &entry_directory).expect("make the link");
        count_entries(cache.path()).expect_err("no count");
    }
}
