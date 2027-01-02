use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use thiserror::Error;

/// The thread has stopped before the end of its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the work has stopped before its end")]
pub struct Stopped;

/// What another thread is making.
#[derive(Debug)]
pub struct Pending<T>(Receiver<T>);

impl<T: Send + 'static> Pending<T> {
    /// Starts the work in a thread of its own.
    ///
    /// # Errors
    /// Fails when the system refuses another thread.
    pub fn start(name: &str, work: impl FnOnce() -> T + Send + 'static) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        // Keep warnings with the test that asked for this work.
        #[cfg(test)]
        let work = {
            let dispatch = tracing::dispatcher::get_default(Clone::clone);
            move || tracing::dispatcher::with_default(&dispatch, work)
        };
        let work = move || {
            // Nobody waits any more when the game has been left meanwhile.
            let _ = sender.send(work());
        };
        thread::Builder::new().name(name.to_owned()).spawn(work)?;
        Ok(Self(receiver))
    }

    /// What has been made, or nothing when it is not ready.
    pub fn poll(&self) -> Option<Result<T, Stopped>> {
        match self.0.try_recv() {
            Ok(made) => Some(Ok(made)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Stopped)),
        }
    }

    /// Waits for the end of the work.
    ///
    /// # Errors
    /// Fails when the thread has stopped before it.
    pub fn wait(self) -> Result<T, Stopped> {
        self.0.recv().map_err(|_| Stopped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_is_given_once_it_is_done() {
        let (release, released) = mpsc::channel::<()>();
        let pending = Pending::start("test", move || {
            released.recv().expect("a signal");
            3
        });
        let pending = pending.expect("a thread");
        assert_eq!(pending.poll(), None);
        release.send(()).expect("a thread that waits");
        assert_eq!(pending.wait(), Ok(3));
    }

    #[test]
    fn a_thread_that_stops_is_told() {
        let (sender, receiver) = mpsc::sync_channel::<u8>(1);
        drop(sender);
        let pending = Pending(receiver);
        assert_eq!(pending.poll(), Some(Err(Stopped)));
        assert_eq!(pending.wait(), Err(Stopped));
    }
}
