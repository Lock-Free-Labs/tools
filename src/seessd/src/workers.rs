//! One thread for each disk, which reads its SMART values.
//!
//! A controller that hangs or resets answers no command until the time limit of the
//! driver. Only the live view uses this module, because its loop also reads the keys and
//! draws the charts.
//!
//! The thread of a disk waits for the driver, and the loop waits only [`PATIENCE`] for
//! the thread.

use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::disks::Controller;
use crate::smart::{Fault, Health};

/// The longest wait of one reading for the answer of one disk.
///
/// Each reading waits at most this time for each disk that does not answer. That is
/// below the shortest interval of 250 ms.
pub const PATIENCE: Duration = Duration::from_millis(200);

/// What one read of a disk gives.
type Answer = Result<Health, Fault>;

/// The readers of the SMART values of the disks.
pub struct Workers {
    /// One worker for each disk.
    workers: Vec<Worker>,
}

/// The thread of one disk, as the caller sees it.
///
/// The thread ends when this value goes away. A thread that waits for the driver ends
/// after that wait.
struct Worker {
    /// The disk of the thread.
    disk: Controller,
    /// Each message asks the thread for one read.
    requests: Sender<()>,
    /// The results of the reads.
    answers: Receiver<Answer>,
    /// A request has no answer yet.
    in_flight: bool,
}

impl Workers {
    /// Starts one thread for each of `disks`, which gets the values from `read`.
    ///
    /// # Errors
    ///
    /// Returns the error of the system for a thread that does not start.
    pub fn start(
        disks: impl IntoIterator<Item = Controller>,
        read: impl Fn(Controller) -> Answer + Clone + Send + 'static,
    ) -> io::Result<Self> {
        let workers = disks
            .into_iter()
            .map(|disk| Worker::start(disk, read.clone()))
            .collect::<io::Result<_>>()?;
        Ok(Self { workers })
    }

    /// Starts one reading of all disks: it sends one request to each disk that has no
    /// request in flight.
    ///
    /// The function that this call gives takes the answer of one disk, after a wait of
    /// at most `patience`. `clock` gives the time, as in
    /// [`Reader::poll`](crate::poll::Reader::poll).
    ///
    /// A disk has at most one read at a time. Thus a later reading takes the late answer
    /// of an earlier read.
    ///
    /// # Errors
    ///
    /// The function gives the fault of the read, or [`Fault::NoAnswer`] when no answer
    /// is there.
    pub fn ask<'a>(
        &'a mut self,
        _clock: impl FnMut() -> Instant + 'a,
        patience: Duration,
    ) -> impl FnMut(Controller) -> Answer + 'a {
        for worker in &mut self.workers {
            worker.request();
        }
        move |disk| {
            self.workers
                .iter_mut()
                .find(|worker| worker.disk == disk)
                .map_or(Err(Fault::NoAnswer), |worker| worker.answer(patience))
        }
    }
}

impl Worker {
    /// The worker of `disk`, whose thread gets `requests` and sends `answers`.
    fn new(disk: Controller, requests: Sender<()>, answers: Receiver<Answer>) -> Self {
        Self {
            disk,
            requests,
            answers,
            in_flight: false,
        }
    }

    /// Starts the thread of `disk`.
    fn start(
        disk: Controller,
        read: impl Fn(Controller) -> Answer + Send + 'static,
    ) -> io::Result<Self> {
        let (requests, asked) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        thread::Builder::new()
            .name(format!("smart-{disk}"))
            .spawn(move || {
                for () in asked {
                    if answer.send(read(disk)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self::new(disk, requests, answers))
    }

    /// Asks the thread for one read, if no request is in flight. A thread that is gone
    /// takes no request.
    fn request(&mut self) {
        if !self.in_flight {
            self.in_flight = self.requests.send(()).is_ok();
        }
    }

    /// The answer of the request in flight, after a wait of at most `patience`. With no
    /// request in flight, there is no answer.
    fn answer(&mut self, patience: Duration) -> Answer {
        if !self.in_flight {
            return Err(Fault::NoAnswer);
        }
        let answer = self
            .answers
            .recv_timeout(patience)
            .map_err(|_| Fault::NoAnswer)?;
        self.in_flight = false;
        answer
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
    use std::sync::{Arc, Mutex, PoisonError};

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
        /// The second disk. It answers at once, unless it hangs too.
        healthy: Controller,
        /// Ends one read of the stuck disk, which then gives this temperature.
        release: Sender<i32>,
        /// Keeps the reads of a second disk that hangs in their wait.
        _release_second: Sender<i32>,
        /// One message for each read of the stuck disk that started.
        started: Receiver<()>,
        /// One message for each read of the stuck disk that ended.
        ended: Receiver<()>,
    }

    /// What the second disk of [`Hung`] does.
    #[derive(Clone, Copy, PartialEq)]
    enum Second {
        /// It answers at once.
        Answers,
        /// Each of its reads waits for the test, as the reads of the first disk do.
        Hangs,
    }

    /// Makes [`Hung`].
    fn hung(second: Second) -> Hung {
        let [stuck, healthy] = two_disks();
        // One channel for each disk, thus no stuck read waits for the other one.
        let (release, released) = mpsc::channel();
        let (release_second, released_second) = mpsc::channel();
        let released = Arc::new(Mutex::new(released));
        let released_second = Arc::new(Mutex::new(released_second));
        let (start, started) = mpsc::channel();
        let (end, ended) = mpsc::channel();
        let workers = Workers::start([stuck, healthy], move |disk| {
            if disk != stuck && second == Second::Answers {
                return Ok(values(HEALTHY));
            }
            let released = if disk == stuck {
                &released
            } else {
                &released_second
            };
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
            _release_second: release_second,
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
            let health = workers.ask(Instant::now, testwait::EVENT_BOUND)(disk).expect("values");
            assert_eq!(health, values(temperature));
        }
    }

    /// The driver gets at most one command of a disk, and a disk that hangs does not
    /// delay a different disk.
    #[test]
    fn a_disk_that_does_not_answer_gets_one_read_and_delays_no_other_disk() {
        let mut hung = hung(Second::Answers);
        for _ in 0..2 {
            let answer = hung.workers.ask(Instant::now, Duration::ZERO)(hung.stuck);
            assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
        }
        let health = hung.workers.ask(Instant::now, testwait::EVENT_BOUND)(hung.healthy);
        assert_eq!(health.expect("values"), values(HEALTHY));
        assert_eq!(hung.ended.try_recv(), Err(TryRecvError::Empty));

        hung.release.send(1).expect("a read that waits");
        let late = hung.workers.ask(Instant::now, testwait::EVENT_BOUND)(hung.stuck);
        assert_eq!(late.expect("the late values"), values(1));
        assert_eq!(hung.started.try_recv(), Ok(()));
        assert_eq!(
            hung.started.recv_timeout(QUIET),
            Err(RecvTimeoutError::Timeout)
        );
    }

    #[test]
    fn the_read_after_a_late_answer_is_a_new_one() {
        let mut hung = hung(Second::Answers);
        let answer = hung.workers.ask(Instant::now, Duration::ZERO)(hung.stuck);
        assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
        for temperature in [1, 2] {
            hung.release.send(temperature).expect("an open channel");
            let health = hung.workers.ask(Instant::now, testwait::EVENT_BOUND)(hung.stuck);
            assert_eq!(health.expect("values"), values(temperature));
        }
    }

    #[test]
    fn a_request_of_an_earlier_reading_gets_no_second_wait() {
        let mut hung = hung(Second::Answers);
        let first = hung.workers.ask(Instant::now, Duration::ZERO)(hung.stuck);
        assert!(matches!(first, Err(Fault::NoAnswer)), "{first:?}");
        let patience = testwait::EVENT_BOUND.saturating_mul(2);
        let second = hung.workers.ask(Instant::now, patience)(hung.stuck);
        assert!(matches!(second, Err(Fault::NoAnswer)), "{second:?}");
        assert_eq!(hung.ended.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn all_disks_of_one_reading_share_one_wait() {
        let mut hung = hung(Second::Hangs);
        let patience = testwait::EVENT_BOUND.saturating_mul(2);
        // The clock of the test: the whole patience passes after the requests.
        let start = Instant::now();
        let mut looks = 0;
        let clock = move || {
            looks += 1;
            if looks == 1 {
                start
            } else {
                start + patience
            }
        };
        let mut reading = hung.workers.ask(clock, patience);
        for disk in [hung.stuck, hung.healthy] {
            let answer = reading(disk);
            assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
        }
    }

    #[test]
    fn a_read_that_panics_gives_no_answer_each_time() {
        let [disk, _] = two_disks();
        let mut workers =
            Workers::start([disk], |_| panic!("a read that panics")).expect("the workers");
        for _ in 0..2 {
            let answer = workers.ask(Instant::now, testwait::EVENT_BOUND)(disk);
            assert!(matches!(answer, Err(Fault::NoAnswer)), "{answer:?}");
        }
    }

    #[test]
    fn a_disk_with_no_worker_gives_no_answer() {
        let [first, second] = two_disks();
        let mut workers = Workers::start([first], |_| Ok(values(1))).expect("the workers");
        let answer = workers.ask(Instant::now, testwait::EVENT_BOUND)(second);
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
        let mut hung = hung(Second::Answers);
        let polls = reader.poll(Instant::now, |disk| {
            let patience = if disk == hung.stuck {
                Duration::ZERO
            } else {
                testwait::EVENT_BOUND
            };
            hung.workers.ask(Instant::now, patience)(disk)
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
