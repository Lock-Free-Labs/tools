//! One thread for each disk, which reads its SMART values.
//!
//! A controller that hangs or resets answers no command until the time limit of the
//! driver. Only the live view uses this module, because its loop also reads the keys and
//! draws the charts.
//!
//! The thread of a disk waits for the driver. Each reading of the loop waits at most
//! [`PATIENCE`] for all threads together, and only for the commands that it sent.

use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::disks::Controller;
use crate::smart::{Fault, Health};

/// The longest wait of one reading for the answers of all disks together.
///
/// A reading waits for a command only if it sent that command. Thus a disk that does not
/// answer delays one reading only. This time is below the shortest interval of 250 ms.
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
    /// The end of the wait for the answer of the request in flight. `None` when no
    /// request is in flight.
    waits_until: Option<Instant>,
    /// A late answer, until the reading that found it gives its own answer.
    late: Option<Answer>,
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
    /// The function that this call gives takes the answer of one disk. The waits of this
    /// reading for all disks end together, `patience` after this call. A request of an
    /// earlier reading keeps the end of its wait. `clock` gives the time, as in
    /// [`Reader::poll`](crate::poll::Reader::poll).
    ///
    /// A disk has at most one read at a time. A late answer is the answer of an earlier
    /// reading that is there at this call. This call takes it, sends a new request, and
    /// the reading waits for the new one.
    ///
    /// # Errors
    ///
    /// The function gives the fault of the read. When no answer is there, it gives the
    /// fault of the late answer that this reading found, because that fault holds the
    /// cause. Else it gives [`Fault::NoAnswer`], with the values of that late answer.
    pub fn ask<'a>(
        &'a mut self,
        mut clock: impl FnMut() -> Instant + 'a,
        patience: Duration,
    ) -> impl FnMut(Controller) -> Answer + 'a {
        let until = clock() + patience;
        for worker in &mut self.workers {
            worker.request(until);
        }
        move |disk| {
            self.workers
                .iter_mut()
                .find(|worker| worker.disk == disk)
                .map_or(Err(Fault::NoAnswer { late: None }), |worker| {
                    worker.answer(clock())
                })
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
            waits_until: None,
            late: None,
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

    /// Takes a late answer, if one is there. Then it asks the thread for one read, if no
    /// request is in flight, and keeps `until` as the end of the wait for its answer. A
    /// thread that is gone takes no request.
    fn request(&mut self, until: Instant) {
        if self.waits_until.is_some() {
            let Ok(answer) = self.answers.try_recv() else {
                return;
            };
            self.late = Some(answer);
        }
        self.waits_until = self.requests.send(()).is_ok().then_some(until);
    }

    /// The answer of the request in flight, after a wait until the end of its wait at
    /// the latest. `now` is the time of this call. With no request in flight, there is no
    /// answer. The fault is then the one that [`Workers::ask`] describes.
    fn answer(&mut self, now: Instant) -> Answer {
        let no_answer = match self.late.take() {
            Some(Err(fault)) => fault,
            Some(Ok(values)) => Fault::NoAnswer { late: Some(values) },
            None => Fault::NoAnswer { late: None },
        };
        let Some(until) = self.waits_until else {
            return Err(no_answer);
        };
        let answer = self
            .answers
            .recv_timeout(until.saturating_duration_since(now))
            .map_err(|_| no_answer)?;
        self.waits_until = None;
        answer
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
    use std::sync::{Arc, Mutex, PoisonError};

    use blockdev::testing::Tree;

    use super::*;
    use crate::fixture;
    use crate::poll::Reader;

    /// The temperature of the disk that answers at once.
    const HEALTHY: i32 = 30;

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

    /// Workers for two disks. Each read of the first one waits until the test ends, as a
    /// command of a controller that hangs does.
    struct Hung {
        /// The workers under test.
        workers: Workers,
        /// The disk that waits.
        stuck: Controller,
        /// The second disk. It answers at once, unless it hangs too.
        healthy: Controller,
        /// Keeps the reads of the disks that hang in their wait.
        _releases: [Sender<()>; 2],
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
            // The limit ends a test whose `ask` runs this read on its own thread.
            let released = released.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = released.recv_timeout(testwait::EVENT_BOUND);
            // The test can end before this send.
            let _ = end.send(());
            Err(Fault::NeedsRoot)
        })
        .expect("the workers");
        Hung {
            workers,
            stuck,
            healthy,
            _releases: [release, release_second],
            ended,
        }
    }

    /// A worker whose other channel ends the test holds. Thus the test plays the thread.
    struct Held {
        /// The workers under test.
        workers: Workers,
        /// The disk of the worker.
        disk: Controller,
        /// One message for each request of the worker.
        asked: Receiver<()>,
        /// Gives the worker the answer of one request.
        answer: Sender<Answer>,
    }

    /// Makes [`Held`].
    fn held() -> Held {
        let [disk, _] = two_disks();
        let (requests, asked) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        Held {
            workers: Workers {
                workers: vec![Worker::new(disk, requests, answers)],
            },
            disk,
            asked,
            answer,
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
        let health = hung.workers.ask(Instant::now, testwait::EVENT_BOUND)(hung.healthy);
        assert_eq!(health.expect("values"), values(HEALTHY));
        assert_eq!(hung.ended.try_recv(), Err(TryRecvError::Empty));

        let mut held = held();
        for _ in 0..2 {
            let answer = held.workers.ask(Instant::now, Duration::ZERO)(held.disk);
            assert!(matches!(answer, Err(Fault::NoAnswer { .. })), "{answer:?}");
        }
        assert_eq!(held.asked.try_iter().count(), 1);
    }

    /// Makes [`Held`] with a request whose answer did not come in its reading.
    fn unanswered() -> Held {
        let mut held = held();
        let answer = held.workers.ask(Instant::now, Duration::ZERO)(held.disk);
        assert!(
            matches!(answer, Err(Fault::NoAnswer { late: None })),
            "{answer:?}"
        );
        assert_eq!(held.asked.try_iter().count(), 1);
        held
    }

    #[test]
    fn a_reading_after_a_late_answer_sends_a_new_request_and_gives_its_answer() {
        let mut held = unanswered();
        held.answer.send(Ok(values(1))).expect("an open channel");
        let mut reading = held.workers.ask(Instant::now, Duration::ZERO);
        assert_eq!(held.asked.try_iter().count(), 1);
        held.answer.send(Ok(values(2))).expect("an open channel");
        assert_eq!(reading(held.disk).expect("values"), values(2));
    }

    #[test]
    fn a_late_answer_with_no_new_one_is_no_answer_with_the_late_values() {
        let mut held = unanswered();
        held.answer.send(Ok(values(1))).expect("an open channel");
        let answer = held.workers.ask(Instant::now, Duration::ZERO)(held.disk);
        assert!(
            matches!(answer, Err(Fault::NoAnswer { late: Some(late) }) if late == values(1)),
            "{answer:?}"
        );
        assert_eq!(held.asked.try_iter().count(), 1);

        let answer = held.workers.ask(Instant::now, Duration::ZERO)(held.disk);
        assert!(
            matches!(answer, Err(Fault::NoAnswer { late: None })),
            "{answer:?}"
        );
        assert_eq!(held.asked.try_iter().count(), 0);
    }

    /// The late fault holds the cause, for example the time limit of the driver.
    #[test]
    fn a_late_fault_with_no_new_answer_shows_in_one_reading() {
        let mut held = unanswered();
        held.answer
            .send(Err(Fault::NeedsRoot))
            .expect("an open channel");
        let answer = held.workers.ask(Instant::now, Duration::ZERO)(held.disk);
        assert!(matches!(answer, Err(Fault::NeedsRoot)), "{answer:?}");
        assert_eq!(held.asked.try_iter().count(), 1);

        let answer = held.workers.ask(Instant::now, Duration::ZERO)(held.disk);
        assert!(
            matches!(answer, Err(Fault::NoAnswer { late: None })),
            "{answer:?}"
        );
        assert_eq!(held.asked.try_iter().count(), 0);
    }

    #[test]
    fn a_request_of_an_earlier_reading_gets_no_second_wait() {
        let mut hung = hung(Second::Answers);
        let first = hung.workers.ask(Instant::now, Duration::ZERO)(hung.stuck);
        assert!(matches!(first, Err(Fault::NoAnswer { .. })), "{first:?}");
        let patience = testwait::EVENT_BOUND.saturating_mul(2);
        let second = hung.workers.ask(Instant::now, patience)(hung.stuck);
        assert!(matches!(second, Err(Fault::NoAnswer { .. })), "{second:?}");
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
            assert!(matches!(answer, Err(Fault::NoAnswer { .. })), "{answer:?}");
        }
    }

    #[test]
    fn a_read_that_panics_gives_no_answer_each_time() {
        let [disk, _] = two_disks();
        let mut workers =
            Workers::start([disk], |_| panic!("a read that panics")).expect("the workers");
        for _ in 0..2 {
            let answer = workers.ask(Instant::now, testwait::EVENT_BOUND)(disk);
            assert!(matches!(answer, Err(Fault::NoAnswer { .. })), "{answer:?}");
        }
    }

    #[test]
    fn a_disk_with_no_worker_gives_no_answer() {
        let [first, second] = two_disks();
        let mut workers = Workers::start([first], |_| Ok(values(1))).expect("the workers");
        let answer = workers.ask(Instant::now, testwait::EVENT_BOUND)(second);
        assert!(matches!(answer, Err(Fault::NoAnswer { .. })), "{answer:?}");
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
        // The clock of the test: the wait is over only while the stuck disk has its turn.
        let start = Instant::now();
        let stuck_turn = Cell::new(false);
        let clock = || {
            if stuck_turn.get() {
                start + testwait::EVENT_BOUND
            } else {
                start
            }
        };
        let mut reading = hung.workers.ask(clock, testwait::EVENT_BOUND);
        let polls = reader
            .poll(Instant::now, |disk| {
                stuck_turn.set(disk == hung.stuck);
                reading(disk)
            })
            .disks;
        let [first, second] = &polls[..] else {
            panic!("one poll for each disk: {polls:?}");
        };
        assert!(
            first.counters.is_ok() && second.counters.is_ok(),
            "{polls:?}"
        );
        assert!(
            matches!(first.health, Err(Fault::NoAnswer { .. })),
            "{polls:?}"
        );
        assert_eq!(second.health.as_ref().ok(), Some(&values(HEALTHY)));
    }
}
