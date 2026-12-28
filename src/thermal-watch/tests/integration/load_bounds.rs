//! Tests that the load generator obeys its deadline.
//!
//! A load generator whose only stop is a call after the loop is a load
//! generator that never stops when the caller dies. These tests hold that
//! guarantee: the workers end on their own deadline, with nothing calling
//! `stop`.
//!
//! Parallel safety: every test here uses only threads of its own process and a
//! deadline it computes itself. Nothing is keyed on a shared name. The test that
//! measures the processor time of the whole process runs in a process of its own,
//! because the other tests of this binary are threads of the same process.

use std::thread::sleep;
use std::time::{Duration, Instant};

use gitscratch::testing::{child_ran, run_child_half};
use thermal_watch::load::{performance_core_count, Load};

/// The variable that tells the processor-time test that it runs as the child.
const CHILD_MARKER: &str = "THERMAL_WATCH_PROCESSOR_TIME_CHILD";

/// The processor time that proves that the workers do work.
///
/// Workers that sleep in a loop also use some processor time, and so do the polls
/// of the test. This value is more than two workers that sleep for 100 us at a
/// time use in [`testwait::EVENT_BOUND`], thus a wait that long does not hide them.
const PROOF_OF_WORK: Duration = Duration::from_secs(2);

/// The pause between two reads of the processor time.
///
/// Each read uses processor time of the same process. A shorter pause thus lets
/// the polls hide a part of the work that the workers do not do.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[test]
fn starts_one_worker_for_each_thread_asked_for() {
    let load = Load::start(3, Instant::now() + Duration::from_millis(200));
    assert_eq!(load.worker_count(), 3);
    load.stop();
}

#[test]
fn every_worker_ends_at_its_deadline_with_nothing_calling_stop() {
    let load = Load::start(2, Instant::now() + Duration::from_millis(300));

    // Deliberately never call `stop`. The deadline alone must end the work.
    sleep(Duration::from_millis(1_500));

    let before = Instant::now();
    load.stop();
    assert!(
        before.elapsed() < testwait::EVENT_BOUND,
        "the deadline is over, but the join of the workers did not end"
    );
}

#[test]
fn stop_ends_the_workers_well_before_a_distant_deadline() {
    let load = Load::start(2, Instant::now() + Duration::from_secs(600));

    let before = Instant::now();
    load.stop();
    assert!(
        before.elapsed() < testwait::EVENT_BOUND,
        "stop must not wait for a deadline ten minutes away"
    );
}

#[test]
fn a_deadline_already_past_starts_no_lasting_work() {
    let load = Load::start(2, Instant::now() - Duration::from_secs(1));
    let before = Instant::now();
    load.stop();
    assert!(before.elapsed() < testwait::EVENT_BOUND);
}

#[test]
fn asking_for_no_workers_starts_none() {
    let load = Load::start(0, Instant::now() + Duration::from_secs(600));
    assert_eq!(load.worker_count(), 0);
    load.stop();
}

#[test]
fn the_machine_reports_at_least_one_performance_core() {
    let count = performance_core_count();
    assert!(
        count >= 1,
        "every machine has at least one core, got {count}"
    );
    assert!(count < 1_024, "a count of {count} cores is not credible");
}

/// The workers use the processor, and do not only wait for their deadline.
///
/// The scheduler decides how much processor time the workers get in a second.
/// Thus the test waits until they used [`PROOF_OF_WORK`], and it does not measure
/// a fixed time. The deadline of the workers is after the end of that wait.
#[test]
fn the_workers_actually_consume_processor_time() {
    if std::env::var_os(CHILD_MARKER).is_none() {
        let outcome = run_child_half(
            "load_bounds::the_workers_actually_consume_processor_time",
            |child| {
                child.env(CHILD_MARKER, "1");
            },
        );
        if let Err(report) = outcome {
            panic!("{report}");
        }
        return;
    }

    let load = Load::start(2, Instant::now() + testwait::PARTNER_LIFE);
    let before = processor_time();
    let start = Instant::now();
    let mut used = Duration::ZERO;
    while used <= PROOF_OF_WORK && start.elapsed() < testwait::EVENT_BOUND {
        sleep(POLL_INTERVAL);
        used = processor_time().saturating_sub(before);
    }
    load.stop();

    assert!(
        used > PROOF_OF_WORK,
        "two workers must use more than {PROOF_OF_WORK:?} of processor time in {:?}, got {used:?}",
        testwait::EVENT_BOUND
    );
    child_ran();
}

/// Processor time this process has used, both in user code and in the kernel.
fn processor_time() -> Duration {
    // SAFETY: `getrusage` writes one `rusage` into the pointer it is given, and
    // the pointer is to a live local. The zeroed value is a valid `rusage`.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut usage), 0);
        usage
    };
    // `tv_usec` is `i32` on macOS and `i64` on Linux. A conversion to `u64`
    // can fail from both, thus one form compiles clean on both platforms.
    let seconds = |t: libc::timeval| {
        Duration::from_secs(t.tv_sec.unsigned_abs())
            + Duration::from_micros(
                u64::try_from(t.tv_usec).expect("the kernel reports no negative microseconds"),
            )
    };
    seconds(usage.ru_utime) + seconds(usage.ru_stime)
}
