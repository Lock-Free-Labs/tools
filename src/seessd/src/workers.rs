//! One thread for each disk, which reads its SMART values.
//!
//! A controller that hangs or resets answers no command until the time limit of the
//! driver. Only the live view uses this module, because its loop also reads the keys and
//! draws the charts.

use std::io;
use std::time::Duration;

use crate::disks::Controller;
use crate::smart::{Fault, Health};

/// The longest wait of one reading for the answer of one disk.
#[cfg_attr(
    test,
    expect(dead_code, reason = "the live view does not use the value yet")
)]
pub const PATIENCE: Duration = Duration::from_millis(200);

/// What one read of a disk gives.
type Answer = Result<Health, Fault>;

/// The readers of the SMART values of the disks.
pub struct Workers {
    /// The read of one disk.
    read: Box<dyn Fn(Controller) -> Answer + Send>,
}

impl Workers {
    /// Makes the readers of `disks`, which get the values from `read`.
    ///
    /// # Errors
    ///
    /// Returns the error of the system for a thread that does not start.
    pub fn start(
        disks: impl IntoIterator<Item = Controller>,
        read: impl Fn(Controller) -> Answer + Clone + Send + 'static,
    ) -> io::Result<Self> {
        let _ = disks;
        Ok(Self {
            read: Box::new(read),
        })
    }

    /// The values of `disk`, after a wait of at most `patience`.
    ///
    /// # Errors
    ///
    /// Returns the fault of the read, or [`Fault::NoAnswer`] when no answer is there.
    pub fn ask(&mut self, disk: Controller, patience: Duration) -> Answer {
        let _ = patience;
        (self.read)(disk)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Instant;

    use blockdev::testing::Tree;

    use super::*;
    use crate::fixture;
    use crate::poll::Reader;

    /// The temperature of the disk that answers at once.
    const HEALTHY: i32 = 30;

    /// The time in which no second read of the stuck disk must start.
    const QUIET: Duration = Duration::from_millis(200);

    /// The disks `nvme0` and `nvme1`.
    fn two_disks() -> [Controller; 2] {
        let disks = fixture::disks(&[("nvme0", "A"), ("nvme1", "B")]);
        match &disks[..] {
            [first, second] => [first.controller, second.controller],
            _ => panic!("two disks: {disks:?}"),
        }
    }

    /// Good values with the temperature `temperature`, which tells the reads apart.
    fn values(temperature: i32) -> Health {
        fixture::health(temperature, 1, 1, 1)
    }

    /// Workers for two disks. Each read of the first one waits for the test, as a
    /// command of a controller that hangs does.
    struct Hung {
        /// The workers under test.
        workers: Workers,
        /// The disk that waits.
        stuck: Controller,
        /// The disk that answers at once.
        healthy: Controller,
        /// Ends one read of the stuck disk, which then gives this temperature.
        release: Sender<i32>,
        /// One message for each read of the stuck disk that started.
        started: Receiver<()>,
        /// One message for each read of the stuck disk that ended.
        ended: Receiver<()>,
    }

    /// Makes [`Hung`].
    fn hung() -> Hung {
        let [stuck, healthy] = two_disks();
        let (release, released) = mpsc::channel();
        let released = Arc::new(Mutex::new(released));
        let (start, started) = mpsc::channel();
        let (end, ended) = mpsc::channel();
        let workers = Workers::start([stuck, healthy], move |disk| {
            if disk != stuck {
                return Ok(values(HEALTHY));
            }
            // The test can end before these sends.
            let _ = start.send(());
            // The limit ends a test whose `ask` runs this read on its own thread.
            let released = released.lock().unwrap_or_else(PoisonError::into_inner);
            let answer = released.recv_timeout(testwait::EVENT_BOUND);
            let _ = end.send(());
            answer.map(values).map_err(|_| Fault::NeedsRoot)
        })
        .expect("the workers");
        Hung {
            workers,
            stuck,
            healthy,
            release,
            started,
            ended,
        }
    }

    #[test]
    fn a_disk_that_answers_gives_its_values() {
        let [first, second] = two_disks();
        let mut workers = Workers::start([first, second], move |disk| {
            Ok(values(if disk == first { 1 } else { 2 }))
        })
        .expect("the workers");
        for (disk, temperature) in [(second, 2), (first, 1), (second, 2)] {
            let health = workers.ask(disk, testwait::EVENT_BOUND).expect("values");
            assert_eq!(health, values(temperature));
        }
    }

    /// The driver gets at most one command of a disk, and a disk that hangs does not
    /// delay a different disk.
    #[test]
    fn a_disk_that_does_not_answer_gets_one_read_and_delays_no_other_disk() {
        let mut hung = hung();
        for _ in 0..2 {
            let answer = hung.workers.ask(hung.stuck, Duration::ZERO);
            assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
        }
        let health = hung.workers.ask(hung.healthy, testwait::EVENT_BOUND);
        assert_eq!(health.expect("values"), values(HEALTHY));
        assert_eq!(hung.ended.try_recv(), Err(TryRecvError::Empty));

        hung.release.send(1).expect("a read that waits");
        let late = hung.workers.ask(hung.stuck, testwait::EVENT_BOUND);
        assert_eq!(late.expect("the late values"), values(1));
        assert_eq!(hung.started.try_recv(), Ok(()));
        assert_eq!(
            hung.started.recv_timeout(QUIET),
            Err(RecvTimeoutError::Timeout)
        );
    }

    #[test]
    fn the_read_after_a_late_answer_is_a_new_one() {
        let mut hung = hung();
        let answer = hung.workers.ask(hung.stuck, Duration::ZERO);
        assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
        for temperature in [1, 2] {
            hung.release.send(temperature).expect("an open channel");
            let health = hung.workers.ask(hung.stuck, testwait::EVENT_BOUND);
            assert_eq!(health.expect("values"), values(temperature));
        }
    }

    #[test]
    fn a_read_that_panics_gives_no_answer_each_time() {
        let [disk, _] = two_disks();
        let mut workers =
            Workers::start([disk], |_| panic!("a read that panics")).expect("the workers");
        for _ in 0..2 {
            let answer = workers.ask(disk, testwait::EVENT_BOUND);
            assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
        }
    }

    #[test]
    fn a_disk_with_no_worker_gives_no_answer() {
        let [first, second] = two_disks();
        let mut workers = Workers::start([first], |_| Ok(values(1))).expect("the workers");
        let answer = workers.ask(second, testwait::EVENT_BOUND);
        assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
    }

    /// The charts of the healthy disks continue: one reading has the counters of each
    /// disk, also of the disk that does not answer.
    #[test]
    fn a_reading_with_a_disk_that_does_not_answer_has_the_data_of_each_disk() {
        let tree = Tree::new();
        for name in ["nvme0", "nvme1"] {
            tree.write(&format!("sys/class/nvme/{name}/model"), "A model\n");
            tree.disk(&format!("{name}n1"), 0, 0);
        }
        let reader = Reader::open(tree.root(), &[]).expect("a reader");
        let mut hung = hung();
        let polls = reader.poll(Instant::now, |disk| {
            let patience = if disk == hung.stuck {
                Duration::ZERO
            } else {
                testwait::EVENT_BOUND
            };
            hung.workers.ask(disk, patience)
        });
        let [first, second] = &polls[..] else {
            panic!("one poll for each disk: {polls:?}");
        };
        assert!(
            first.counters.is_ok() && second.counters.is_ok(),
            "{polls:?}"
        );
        assert!(matches!(first.health, Err(Fault::NoAnswer)), "{polls:?}");
        assert_eq!(second.health.as_ref().ok(), Some(&values(HEALTHY)));
    }
}
