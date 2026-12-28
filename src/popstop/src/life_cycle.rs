//! The life cycle of a copy of popstop (macOS only).
//!
//! A copy takes the instance lock, starts the keepalive signal, reports that
//! it plays, and then waits for a signal. On a signal it ramps the signal
//! down, stops the output unit, and releases the lock.
//!
//! The crate `stopsignals` gives the signals that stop a copy. `SIGINT` is
//! Ctrl-C at a terminal. `SIGHUP` arrives when the terminal of a foreground
//! copy closes, and it stops that copy in the same quiet way. `SIGTERM` is what
//! `popstop --stop` sends, and what a system that shuts down sends.
//!
//! A `SIGHUP` or a `SIGINT` that the parent set to ignore stays ignored, thus a
//! copy under `nohup` plays on when its terminal closes. A copy whose parent set
//! `SIGTERM` to ignore does not start, because `popstop --stop` cannot stop it.
//!
//! [`run`] holds that life cycle for every mode. The mode and the way to
//! report a ready copy are its parameters, because a background copy tells
//! its parent through a pipe and a foreground copy writes to its terminal. A
//! step that runs once the copy holds the lock is a parameter too, because a
//! background copy owns its log only from that moment on.
//!
//! The main thread of a copy makes no call of Core Audio, because such a call
//! can last for minutes on a Mac with a heavy load. It starts the time limit
//! first, and then it waits for one [`Event`] after the other. The device
//! thread and the signal thread send them. Thus the time limit and each stop
//! signal end a copy also while its device opens.

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use signal_hook::iterator::Handle;
use signal_hook::low_level::signal_name;

use crate::background::HandshakeBound;
use crate::device::Device;
use crate::device_double::DeviceDouble;
use crate::device_thread::DeviceThread;
use crate::exit_status;
use crate::lock::{self, AcquireError, HolderRecord, LockGuard, Mode, StateDir};
use crate::message;
use crate::output::AudioError;
use crate::process;

/// The priority inside the quality of service class. Zero is the priority of
/// the class itself, which is what popstop wants.
const RELATIVE_QOS: libc::c_int = 0;

/// The name of the thread that waits for a signal.
const SIGNAL_THREAD_NAME: &str = "popstop-signals";

/// What a copy of popstop got on its command line, with the state directory
/// as a full path.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// The full path of the directory of the lock file and the log, from
    /// `--state-dir`. The state directory of the user, when it is `None`.
    ///
    /// Only [`Settings::new`] puts a path here, thus it is never a relative
    /// path.
    state_dir: Option<PathBuf>,
    /// The time after which the copy stops by itself, from `--exit-after`. It
    /// starts at the start of the copy, and not when the device is open.
    pub exit_after: Option<Duration>,
    /// The longest time that a background start waits for the report of its
    /// copy, from `--handshake-bound`. The bound of a user
    /// ([`crate::background::HANDSHAKE_BOUND`]), when it is `None`.
    pub handshake_bound: Option<HandshakeBound>,
    /// The device that the copy keeps awake: the default output device, or the
    /// double from `--device-double`.
    pub(crate) device: Device,
}

impl Settings {
    /// Makes the settings of a copy from the values of its command line.
    ///
    /// A relative `state_dir` becomes a full path here, with the working
    /// directory of this process. This is the one place that does it. Thus
    /// the copy that a background start makes finds the same directory in
    /// the root directory, where it runs. Each message that names the
    /// directory names that full path too, so a refusal of each mode has the
    /// same words, and a stop command that the user copies works in every
    /// directory.
    ///
    /// A full path stays as it is. The path keeps its symbolic links.
    ///
    /// The handshake bound has a type of its own, thus a [`Duration`] does not
    /// pass in its place, and a call that swaps the time limit and the
    /// handshake bound does not compile:
    ///
    /// ```compile_fail
    /// use std::time::Duration;
    ///
    /// use popstop::life_cycle::Settings;
    ///
    /// let exit_after = Some(Duration::from_secs(60));
    /// let handshake_bound = Some(Duration::from_secs(10));
    /// let _ = Settings::new(None, exit_after, handshake_bound);
    /// ```
    ///
    /// The same call with a [`HandshakeBound`] compiles:
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use popstop::background::HandshakeBound;
    /// use popstop::life_cycle::Settings;
    ///
    /// let exit_after = Some(Duration::from_secs(60));
    /// let handshake_bound = Some(HandshakeBound::from_secs(10));
    /// assert!(Settings::new(None, exit_after, handshake_bound).is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a [`Failure`] with the status [`exit_status::ERROR`] when the
    /// full path cannot be found, for example because the working directory
    /// is gone.
    pub fn new(
        state_dir: Option<&Path>,
        exit_after: Option<Duration>,
        handshake_bound: Option<HandshakeBound>,
    ) -> Result<Self, Failure> {
        let state_dir = state_dir
            .map(|path| {
                std::path::absolute(path).map_err(|problem| {
                    Failure::error(&format!(
                        "the full path of the state directory {} cannot be found: {problem}",
                        path.display()
                    ))
                })
            })
            .transpose()?;
        Ok(Self {
            state_dir,
            exit_after,
            handshake_bound,
            device: Device::DefaultOutput,
        })
    }

    /// Gives these settings with `double` in place of the audio device. When
    /// `double` is `None`, the device stays the default output device.
    #[must_use]
    pub fn with_device_double(self, double: Option<DeviceDouble>) -> Self {
        Self {
            device: double.map_or(self.device, Device::Double),
            ..self
        }
    }

    /// Gives the state directory that these settings name.
    ///
    /// # Errors
    ///
    /// Returns a [`Failure`] when the state directory of the user cannot be
    /// found.
    pub(crate) fn state_dir(&self) -> Result<StateDir, Failure> {
        match &self.state_dir {
            Some(path) => Ok(StateDir::new(path.clone())),
            None => StateDir::for_user().map_err(|error| Failure::error(&error)),
        }
    }

    /// Gives the full path of the directory that `--state-dir` named, for the
    /// command that stops the copy that runs and for the copy that a
    /// background start makes. The path is full, thus it names the same
    /// directory in every working directory.
    pub(crate) fn state_dir_argument(&self) -> Option<&Path> {
        self.state_dir.as_deref()
    }
}

/// A run of popstop that did not reach its end.
///
/// The failure carries the exit status and the text for the user. It does not
/// write that text: a foreground copy writes it to stderr, and a background
/// copy sends it to the parent that started it, to its log, or to both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// The exit status of the copy.
    status: u8,
    /// The lines for the user. They carry the name of popstop already.
    message: String,
}

impl Failure {
    /// Makes a failure with the status `status` and the whole text for the
    /// user. The text carries the name of popstop already.
    pub(crate) fn new(status: u8, message: String) -> Self {
        Self { status, message }
    }

    /// Makes the failure of a problem that ends a run, with the status
    /// [`exit_status::ERROR`]. The text of the problem takes the name of
    /// popstop here.
    pub(crate) fn error(problem: &dyn fmt::Display) -> Self {
        Self::new(exit_status::ERROR, message::problem_line(problem))
    }

    /// Gives the exit status of the copy.
    #[must_use]
    pub fn status(&self) -> u8 {
        self.status
    }

    /// Gives the lines for the user.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Ends a copy of popstop because of this failure. The caller wrote the
    /// message already. This function ends the process and does not return.
    ///
    /// A call of Core Audio can still run when a copy failed. A return from
    /// `main` runs the exit handlers of each library. A handler that waits for
    /// a lock of that call keeps the copy alive.
    pub fn end_the_copy(&self) -> ! {
        // A write that fails has no other place to report.
        let _ = io::stdout().flush();
        // SAFETY: `_exit` takes a number by value and does not return. The
        // kernel closes each file and releases the lock.
        unsafe { libc::_exit(self.status.into()) }
    }
}

/// A copy that plays, for the report to the user.
#[derive(Debug, Clone, Copy)]
pub struct Ready<'a> {
    /// The name of the device that stays awake.
    pub device_name: &'a str,
    /// The process ID of the copy.
    pub pid: u32,
}

/// Why a copy stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// A signal arrived. This is its number.
    Signal(libc::c_int),
    /// The time of `--exit-after` passed.
    TimeLimit,
}

impl fmt::Display for StopReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Signal(signal) => match signal_name(signal) {
                Some(name) => write!(f, "{name} arrived"),
                None => write!(f, "the signal {signal} arrived"),
            },
            Self::TimeLimit => f.write_str("the time limit passed"),
        }
    }
}

/// Runs a copy of popstop in the foreground, until a signal stops it.
///
/// It writes the status lines to stdout, and it stops on the signals of
/// [`stopsignals::signals_to_read`]. When `SIGINT` is not one of them, the
/// status lines name the command that stops the copy, and not Ctrl-C.
///
/// # Errors
///
/// Returns a [`Failure`] with the status [`exit_status::ANOTHER_COPY_RUNS`]
/// when another copy holds the lock, and a failure with the status
/// [`exit_status::ERROR`] for every other problem.
pub fn run_foreground(settings: &Settings) -> Result<(), Failure> {
    // The read comes before `run` registers the handlers.
    let ctrl_c_stops = stopsignals::signals_to_read().contains(&libc::SIGINT);
    let stop_command = message::stop_command(settings.state_dir_argument());
    let way_to_stop = if ctrl_c_stops {
        message::WayToStop::CtrlC
    } else {
        message::WayToStop::Command(&stop_command)
    };
    // A foreground copy writes to its terminal and has no log, thus it has
    // nothing to do once it holds the lock.
    run(
        Mode::Foreground,
        settings,
        || {},
        |ready| {
            let mut stdout = io::stdout().lock();
            writeln!(
                stdout,
                "{}",
                message::ready_lines(ready.device_name, ready.pid, way_to_stop)
            )?;
            stdout.flush()
        },
    )
    .map(|_stopped| ())
}

/// Runs a copy of popstop in `mode`, until a signal or the time limit stops it.
/// Gives the reason of the stop.
///
/// The time limit starts here, before the first call of Core Audio. Thus a copy
/// whose device does not open does not outlive it.
///
/// `lock_held` runs once, directly after the copy takes the lock and before
/// it opens the device. `report_ready` tells the user, or the parent process,
/// that the copy plays.
///
/// The run writes nothing to stderr before the copy holds the lock. Thus a
/// copy that another copy refused writes nothing into output that belongs to
/// that other copy. What the caller does with the [`Failure`] is for the
/// caller to decide.
///
/// # Errors
///
/// Returns a [`Failure`] with the status [`exit_status::ANOTHER_COPY_RUNS`]
/// when another copy holds the lock, and a failure with the status
/// [`exit_status::ERROR`] for every other problem. A stop that finds the device
/// still not open is such a problem, because that copy kept no device awake. If
/// the device opened by then, the copy stops in the normal way.
pub fn run(
    mode: Mode,
    settings: &Settings,
    lock_held: impl FnOnce(),
    report_ready: impl FnOnce(&Ready<'_>) -> io::Result<()>,
) -> Result<StopReason, Failure> {
    let deadline = deadline_after(settings.exit_after);
    let qos = set_background_qos();
    let (sender, arrivals) = mpsc::channel();
    let mut events = Events {
        arrivals,
        deadline,
        early_stop: None,
    };

    // The signals come first. From here on, a signal stops this copy in the
    // way that this module says, and never in the way of the system, which
    // ends the process where it stands.
    let _signals = SignalWatch::start(sender.clone())?;

    let dir = settings.state_dir()?;
    let record = own_record(mode)?;
    let guard = acquire(&dir, &record, settings)?;
    lock_held();

    if let Err(problem) = qos {
        // A class that the scheduler refused costs a little power, and
        // nothing else. The run continues. The warning comes only after
        // `lock_held`, because it is about a copy that plays.
        let _ = writeln!(io::stderr(), "{}", message::warning_line(&problem));
    }

    let device = settings.device;
    let device = DeviceThread::start(move || device.open(), sender).map_err(|problem| {
        Failure::error(&format!(
            "the thread that opens the audio device cannot start: {problem}"
        ))
    })?;
    let device_name = events.wait_for_the_device()?;
    let ready = Ready {
        device_name: &device_name,
        pid: record.pid,
    };
    let ran = report_ready(&ready)
        .map_err(|problem| {
            Failure::error(&format!("the status lines cannot be written: {problem}"))
        })
        .and_then(|()| events.wait_for_stop());

    // The device stops on every path, and the lock goes only after it.
    let stopped = device.close();
    drop(guard);
    // A run that failed already reports its own problem. A stop that failed
    // after a good run is the problem that the user reads.
    ran.and_then(|reason| stopped.map(|()| reason))
}

/// Gives the moment at which a copy that starts now stops by itself, or `None`
/// for a copy with no time limit. A limit that the clock cannot hold is no
/// limit.
fn deadline_after(limit: Option<Duration>) -> Option<Instant> {
    limit.and_then(|limit| Instant::now().checked_add(limit))
}

/// Gives the record of this process, for the lock file.
fn own_record(mode: Mode) -> Result<HolderRecord, Failure> {
    let pid = std::process::id();
    let started_at = process::start_time(pid).map_err(|problem| {
        Failure::error(&format!(
            "the start time of this process cannot be read: {problem}"
        ))
    })?;
    Ok(HolderRecord {
        pid,
        mode,
        started_at,
    })
}

/// Takes the instance lock for `record`.
///
/// A copy that holds the lock already makes the refusal that the user reads,
/// with the command that stops that copy.
fn acquire(
    dir: &StateDir,
    record: &HolderRecord,
    settings: &Settings,
) -> Result<LockGuard, Failure> {
    lock::acquire(dir, record).map_err(|error| match error {
        AcquireError::Held(holder) => Failure::new(
            exit_status::ANOTHER_COPY_RUNS,
            message::refusal(
                &holder,
                &message::stop_command(settings.state_dir_argument()),
            ),
        ),
        // The whole error and not the problem inside it: the text must say
        // that the lock file is what popstop could not use.
        problem @ AcquireError::Io(_) => Failure::error(&problem),
    })
}

/// Refuses to continue when the parent of this process set `SIGTERM` to ignore.
///
/// `popstop --stop` sends that signal, thus it cannot stop such a copy. A
/// background start calls this too, before it makes its copy, because the copy
/// inherits the dispositions of the start.
///
/// # Errors
///
/// Returns a [`Failure`] with the status [`exit_status::ERROR`] when
/// `SIGTERM` is ignored.
pub(crate) fn refuse_when_sigterm_is_ignored() -> Result<(), Failure> {
    if stopsignals::signals_to_read().contains(&libc::SIGTERM) {
        Ok(())
    } else {
        Err(sigterm_refusal())
    }
}

/// Gives the refusal of a copy whose parent set `SIGTERM` to ignore.
fn sigterm_refusal() -> Failure {
    Failure::new(exit_status::ERROR, message::sigterm_ignored())
}

/// What the main thread of a copy waits for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    /// A stop signal arrived. This is its number.
    Signal(libc::c_int),
    /// The open of the device returned, with the name of the device or with the
    /// call that failed.
    Opened(Result<String, AudioError>),
    /// The thread with this name ended, thus it sends no more events.
    ThreadEnded(&'static str),
}

/// The end of the channel of events that one thread holds.
///
/// A drop tells the main thread that the thread ended. Thus a thread that
/// panics never leaves the main thread in a wait for an event that cannot
/// arrive.
pub(crate) struct EventSender {
    /// The name of the thread.
    thread: &'static str,
    /// The channel to the main thread.
    events: Sender<Event>,
}

impl EventSender {
    /// Makes the sender of the thread with the name `thread`.
    pub(crate) fn new(thread: &'static str, events: Sender<Event>) -> Self {
        Self { thread, events }
    }

    /// Sends `event` to the main thread.
    pub(crate) fn send(&self, event: Event) {
        // A main thread that ends the copy receives no more events.
        let _ = self.events.send(event);
    }
}

impl Drop for EventSender {
    fn drop(&mut self) {
        self.send(Event::ThreadEnded(self.thread));
    }
}

/// The events of one copy, and the moment at which its time limit passes.
///
/// Each wait blocks on the channel. The main thread never polls. An event that
/// arrived before the wait comes before the time limit, thus a device that
/// opened in time counts as open on a machine of any speed. A device whose open
/// is in the channel behind a stop counts as open too.
struct Events {
    /// The events that arrived.
    arrivals: Receiver<Event>,
    /// The moment at which the copy stops by itself, if it has a time limit.
    deadline: Option<Instant>,
    /// The stop that arrived before the event of a device that opened.
    early_stop: Option<StopReason>,
}

impl Events {
    /// Waits for the next event. Gives [`RecvTimeoutError::Timeout`] when the
    /// time limit passes first.
    fn next(&self) -> Result<Event, RecvTimeoutError> {
        match self.deadline {
            Some(deadline) => self
                .arrivals
                .recv_timeout(deadline.saturating_duration_since(Instant::now())),
            None => self.arrivals.recv().map_err(RecvTimeoutError::from),
        }
    }

    /// Waits until the device is open, and gives its name. If the event of an
    /// open device is in the channel behind a stop, [`Events::wait_for_stop`]
    /// gives that stop.
    ///
    /// # Errors
    ///
    /// Returns a [`Failure`] when the device cannot open, and when a stop signal
    /// or the time limit came first and no event of an open device is in the
    /// channel. The open can still run then.
    fn wait_for_the_device(&mut self) -> Result<String, Failure> {
        let reason = match self.next() {
            Ok(Event::Opened(opened)) => return opened.map_err(|problem| Failure::error(&problem)),
            Ok(Event::Signal(signal)) => StopReason::Signal(signal),
            Err(RecvTimeoutError::Timeout) => StopReason::TimeLimit,
            Ok(Event::ThreadEnded(thread)) => return Err(ended_thread(thread)),
            Err(RecvTimeoutError::Disconnected) => return Err(ended_thread(SIGNAL_THREAD_NAME)),
        };
        // Core Audio can play already. A device in the channel takes the normal
        // path, thus it stops with its ramp down and not with a click.
        let opened = self.arrivals.try_iter().find_map(|event| match event {
            Event::Opened(Ok(name)) => Some(name),
            _ => None,
        });
        if let Some(name) = opened {
            self.early_stop = Some(reason);
            return Ok(name);
        }
        Err(Failure::new(
            exit_status::ERROR,
            message::stopped_before_the_device_opened(&reason),
        ))
    }

    /// Waits until a signal arrives, or until the time limit passes. A stop that
    /// [`Events::wait_for_the_device`] kept ends the wait at once.
    ///
    /// # Errors
    ///
    /// Returns a [`Failure`] when a thread of the copy ended. A copy that waits
    /// for a signal which can no longer arrive waits for ever, thus the wait
    /// ends here instead.
    fn wait_for_stop(&self) -> Result<StopReason, Failure> {
        if let Some(reason) = self.early_stop {
            return Ok(reason);
        }
        loop {
            match self.next() {
                Ok(Event::Signal(signal)) => return Ok(StopReason::Signal(signal)),
                Err(RecvTimeoutError::Timeout) => return Ok(StopReason::TimeLimit),
                Ok(Event::ThreadEnded(thread)) => return Err(ended_thread(thread)),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(ended_thread(SIGNAL_THREAD_NAME))
                }
                // The device thread sends this event one time, and
                // `wait_for_the_device` read it.
                Ok(Event::Opened(_)) => {}
            }
        }
    }
}

/// Gives the failure of a copy whose thread with the name `thread` ended before
/// the copy did.
pub(crate) fn ended_thread(thread: &str) -> Failure {
    Failure::new(exit_status::ERROR, message::thread_ended(thread))
}

/// The registration of the signals that stop popstop.
///
/// A thread of signal-hook sends each signal into the channel of the events.
/// Thus the work after a signal happens on the main thread and not in a
/// handler.
struct SignalWatch {
    /// The handle that ends the iterator of the thread.
    handle: Handle,
    /// The thread that reads the signals.
    thread: Option<JoinHandle<()>>,
}

impl SignalWatch {
    /// Registers the signals that stop popstop, and starts the thread that
    /// sends them into `events`.
    ///
    /// # Errors
    ///
    /// Returns a [`Failure`] when the parent of this process set `SIGTERM` to
    /// ignore. `popstop --stop` sends that signal, thus it cannot stop such a
    /// copy. Returns a failure too when the system refuses a handler or the
    /// thread.
    fn start(events: Sender<Event>) -> Result<Self, Failure> {
        refuse_when_sigterm_is_ignored()?;
        // No iterator means that the parent set each stop signal to ignore,
        // SIGTERM included. That is the same refusal.
        #[expect(
            clippy::disallowed_methods,
            reason = "the drop of SignalWatch ends the signal thread before the process ends, thus it needs the iterator and its handle"
        )]
        let signals = stopsignals::iterator();
        let mut signals = signals
            .map_err(|problem| {
                Failure::error(&format!(
                    "the handlers of the signals cannot be registered: {problem}"
                ))
            })?
            .ok_or_else(sigterm_refusal)?;
        let handle = signals.handle();
        let events = EventSender::new(SIGNAL_THREAD_NAME, events);
        let thread = thread::Builder::new()
            .name(SIGNAL_THREAD_NAME.to_owned())
            .spawn(move || {
                for signal in &mut signals {
                    events.send(Event::Signal(signal));
                }
            })
            .map_err(|problem| {
                Failure::error(&format!(
                    "the thread that waits for a signal cannot start: {problem}"
                ))
            })?;
        Ok(Self {
            handle,
            thread: Some(thread),
        })
    }
}

impl Drop for SignalWatch {
    /// Ends the thread. A signal that arrives after it has no effect, because
    /// signal-hook keeps its handlers until the process ends.
    fn drop(&mut self) {
        self.handle.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Puts the calling thread into the background quality of service class.
///
/// popstop plays a signal that nobody hears, thus it never needs the
/// processor before another program does. The class tells the scheduler so.
///
/// # Errors
///
/// Returns the error of the system when the class cannot be set.
pub(crate) fn set_background_qos() -> io::Result<()> {
    // SAFETY: the call takes its class and its relative priority by value,
    // and it changes only the thread that calls it.
    let status = unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_BACKGROUND, RELATIVE_QOS)
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status))
    }
}

#[cfg(test)]
mod tests {
    use super::{deadline_after, set_background_qos, Event, Events, Failure, Settings, StopReason};
    use crate::device::Device;
    use crate::device_double::DeviceDouble;
    use crate::device_thread::DeviceThread;
    use crate::message;
    use crate::output::AudioError;
    use std::path::Path;
    use std::ptr;
    use std::sync::mpsc::{self, Sender};
    use std::thread;
    use std::time::{Duration, Instant};

    /// The name of the device in the events of these tests.
    const DEVICE_NAME: &str = "Klipsch R-51PM";

    /// The longest time that a test waits for an event.
    const EVENT_BOUND: Duration = testwait::EVENT_BOUND;

    /// Gives the events of a copy to which `sent` arrived, and whose time limit
    /// passes at `deadline`. The sender keeps the channel open.
    fn events(
        deadline: Option<Instant>,
        sent: impl IntoIterator<Item = Event>,
    ) -> (Sender<Event>, Events) {
        let (sender, arrivals) = mpsc::channel();
        for event in sent {
            sender.send(event).expect("send an event");
        }
        let events = Events {
            arrivals,
            deadline,
            early_stop: None,
        };
        (sender, events)
    }

    #[test]
    fn a_device_that_opened_counts_as_open_when_the_limit_passed_before_the_look() {
        let passed = Some(Instant::now());
        let (_sender, mut events) = events(passed, [Event::Opened(Ok(DEVICE_NAME.to_owned()))]);

        assert_eq!(events.wait_for_the_device(), Ok(DEVICE_NAME.to_owned()));
        assert_eq!(events.wait_for_stop(), Ok(StopReason::TimeLimit));
    }

    #[test]
    fn a_stop_before_the_device_opened_names_its_cause() {
        for (deadline, sent, cause) in [
            (None, vec![Event::Signal(libc::SIGTERM)], "SIGTERM arrived"),
            (Some(Instant::now()), Vec::new(), "the time limit passed"),
        ] {
            let (_sender, mut events) = events(deadline, sent);

            let failure = events
                .wait_for_the_device()
                .expect_err("a stop came before the device opened");

            assert_eq!(
                failure.message(),
                message::stopped_before_the_device_opened(&cause)
            );
        }
    }

    #[test]
    fn a_device_that_cannot_open_gives_the_call_that_failed() {
        let problem = AudioError::from_status("AudioOutputUnitStart", -1);
        let (_sender, mut events) = events(None, [Event::Opened(Err(problem.clone()))]);

        assert_eq!(events.wait_for_the_device(), Err(Failure::error(&problem)));
    }

    #[test]
    fn a_signal_that_arrives_while_the_copy_plays_stops_it() {
        let (_sender, mut events) = events(
            None,
            [
                Event::Opened(Ok(DEVICE_NAME.to_owned())),
                Event::Signal(libc::SIGHUP),
            ],
        );

        assert_eq!(events.wait_for_the_device(), Ok(DEVICE_NAME.to_owned()));
        assert_eq!(events.wait_for_stop(), Ok(StopReason::Signal(libc::SIGHUP)));
    }

    #[test]
    fn a_device_that_opened_directly_after_a_stop_counts_as_open() {
        let (_sender, mut events) = events(
            None,
            [
                Event::Signal(libc::SIGINT),
                Event::Signal(libc::SIGHUP),
                Event::Opened(Ok(DEVICE_NAME.to_owned())),
            ],
        );

        assert_eq!(events.wait_for_the_device(), Ok(DEVICE_NAME.to_owned()));
        // The first stop is the reason.
        assert_eq!(events.wait_for_stop(), Ok(StopReason::Signal(libc::SIGINT)));
    }

    #[test]
    fn a_limit_that_the_clock_cannot_hold_is_no_limit() {
        assert_eq!(deadline_after(Some(Duration::MAX)), None);
        assert_eq!(deadline_after(None), None);
        assert!(deadline_after(Some(Duration::from_secs(600))).is_some());
    }

    #[test]
    fn the_device_opens_in_the_background_class() {
        let (class_sender, class) = mpsc::channel();
        let (sender, _arrivals) = mpsc::channel();

        let device = DeviceThread::start(
            move || {
                class_sender
                    .send(qos_class_of_this_thread())
                    .expect("send the class");
                Device::Double(DeviceDouble::Plays).open()
            },
            sender,
        )
        .expect("the thread of the device starts");

        assert_eq!(
            class.recv_timeout(EVENT_BOUND),
            Ok(QOS_CLASS_BACKGROUND),
            "the calls of Core Audio take the processor before another program"
        );
        assert_eq!(device.close(), Ok(()));
    }

    #[test]
    fn a_device_thread_that_panics_ends_the_wait_for_the_device() {
        let (sender, arrivals) = mpsc::channel();
        // The signal thread of a copy keeps the channel open.
        let _signals = sender.clone();
        let _device = DeviceThread::start(|| panic!("the open panics on purpose"), sender)
            .expect("the thread of the device starts");
        let mut events = Events {
            arrivals,
            deadline: deadline_after(Some(EVENT_BOUND)),
            early_stop: None,
        };

        assert_eq!(
            events.wait_for_the_device(),
            Err(super::ended_thread("popstop-device"))
        );
    }

    #[test]
    fn a_channel_that_no_thread_holds_names_the_signal_thread() {
        let (sender, mut events) = events(None, []);
        drop(sender);

        let ended = super::ended_thread(super::SIGNAL_THREAD_NAME);
        assert_eq!(events.wait_for_the_device(), Err(ended.clone()));
        assert_eq!(events.wait_for_stop(), Err(ended));
    }

    #[test]
    fn a_relative_state_directory_becomes_a_full_path_and_a_full_path_stays() {
        // The test reads the working directory and never changes it: the
        // tests of this binary run on many threads, and they share it.
        let working_dir = std::env::current_dir().expect("the working directory of this test");

        let relative = Settings::new(Some(Path::new("state")), None, None)
            .expect("settings with a relative state directory");
        assert_eq!(
            relative.state_dir_argument(),
            Some(working_dir.join("state").as_path()),
            "a relative state directory names a directory in the working directory"
        );

        let full = Path::new("/tmp/state dir");
        let settings =
            Settings::new(Some(full), None, None).expect("settings with a full state directory");
        assert_eq!(
            settings.state_dir_argument(),
            Some(full),
            "a full path stays as it is"
        );

        let none = Settings::new(None, None, None).expect("settings with no state directory");
        assert_eq!(
            none.state_dir_argument(),
            None,
            "no --state-dir names the state directory of the user"
        );
    }

    /// The number of the background class, as `sys/qos.h` gives it.
    const QOS_CLASS_BACKGROUND: u32 = 0x09;

    /// Gives the quality of service class of the calling thread, as a number.
    ///
    /// It reads the class into a `u32`, not into `libc::qos_class_t`. The
    /// system writes any number there, and a number that names no variant of
    /// that enum is not a valid value of it.
    fn qos_class_of_this_thread() -> u32 {
        let mut class = u32::MAX;
        let mut relative_priority = 0;
        // SAFETY: `pthread_get_qos_class_np` writes one `qos_class_t`, which
        // is a `u32`, into `class`, and one `c_int` into
        // `relative_priority`. Both live for the whole call.
        let status = unsafe {
            libc::pthread_get_qos_class_np(
                libc::pthread_self(),
                ptr::from_mut(&mut class).cast::<libc::qos_class_t>(),
                ptr::from_mut(&mut relative_priority),
            )
        };
        assert_eq!(status, 0, "the class of this thread cannot be read");
        class
    }

    #[test]
    fn the_background_class_holds_the_thread_that_asked_for_it() {
        // A thread of its own: the class of a thread of the test harness is
        // not this test to change.
        let class = thread::spawn(|| {
            let before = qos_class_of_this_thread();
            set_background_qos().expect("the background class");
            (before, qos_class_of_this_thread())
        })
        .join()
        .expect("the thread ends");

        assert_eq!(
            class.1, QOS_CLASS_BACKGROUND,
            "the thread runs in class {:#04x} after the call, and it ran in class {:#04x} before \
             it",
            class.1, class.0
        );
    }
}
