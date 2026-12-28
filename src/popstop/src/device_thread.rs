//! The thread that opens and closes the audio device (macOS only).
//!
//! A call of Core Audio can last for minutes on a Mac with a heavy load, and
//! nothing can interrupt it. So a copy makes each of these calls on a thread of
//! its own. The main thread waits for an [`Event`], thus a stop signal and the
//! time limit end the copy also while such a call runs.

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use crate::device::OpenDevice;
use crate::exit_status;
use crate::life_cycle::{self, Event, EventSender, Failure};
use crate::message;
use crate::output::AudioError;

/// The name of the thread.
const DEVICE_THREAD_NAME: &str = "popstop-device";

/// The longest time that a copy waits for the close of its device.
///
/// The close ramps the signal down and then stops the output unit, which takes
/// a small part of this time. A copy that passes the bound ends without the
/// close, and macOS closes the device of a process that ended. The bound is
/// shorter than the time that `popstop --stop` waits for a copy, thus that
/// command also reports the stop of such a copy.
pub(crate) const CLOSE_BOUND: Duration = Duration::from_secs(3);

/// The thread that holds the open device.
///
/// A drop asks the thread to close the device, and it does not wait. A copy
/// that ends while the open runs drops this value.
pub(crate) struct DeviceThread {
    /// The thread closes the device when this end goes away. Nothing goes
    /// through the channel.
    stays_open: Sender<()>,
    /// The result of the close.
    closed: Receiver<Result<(), Failure>>,
}

impl DeviceThread {
    /// Starts the thread, which calls `open` at once. The thread sends
    /// [`Event::Opened`] into `events` when that call returns.
    ///
    /// # Errors
    ///
    /// Returns the error of the system when the thread cannot start.
    pub(crate) fn start(
        open: impl FnOnce() -> Result<OpenDevice, AudioError> + Send + 'static,
        events: Sender<Event>,
    ) -> io::Result<Self> {
        let events = EventSender::new(DEVICE_THREAD_NAME, events);
        let (stays_open, close_asked) = mpsc::channel();
        let (report_close, closed) = mpsc::channel();
        thread::Builder::new()
            .name(DEVICE_THREAD_NAME.to_owned())
            .spawn(move || {
                // A new thread does not get the class of the thread that made
                // it. The main thread warns about a class that the scheduler
                // refused, thus this thread says nothing.
                let _ = life_cycle::set_background_qos();
                let device = match open() {
                    Ok(device) => device,
                    Err(problem) => {
                        events.send(Event::Opened(Err(problem)));
                        return;
                    }
                };
                events.send(Event::Opened(Ok(device.name().to_owned())));
                // This wait ends with an error, because the main thread drops
                // its end and sends nothing.
                let _: Result<(), _> = close_asked.recv();
                let result = device.stop().map_err(|problem| Failure::error(&problem));
                // A copy that ends before the open returned does not wait for
                // the close.
                let _ = report_close.send(result);
            })?;
        Ok(Self { stays_open, closed })
    }

    /// Closes the device, and waits until it is closed, for [`CLOSE_BOUND`] at
    /// most.
    ///
    /// # Errors
    ///
    /// Returns a [`Failure`] that names the Core Audio call that failed, and a
    /// failure when the close passes the bound. The close can still run then.
    pub(crate) fn close(self) -> Result<(), Failure> {
        let Self { stays_open, closed } = self;
        drop(stays_open);
        match closed.recv_timeout(CLOSE_BOUND) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(Failure::new(
                exit_status::ERROR,
                message::did_not_close_within(CLOSE_BOUND),
            )),
            Err(RecvTimeoutError::Disconnected) => {
                Err(life_cycle::ended_thread(DEVICE_THREAD_NAME))
            }
        }
    }
}
