//! A background thread that sleeps until there is something to do, so slow Windows calls never
//! hold up the drawing.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

/// Hands out jobs. Windows' events get a copy, which is why stopping needs its own word: the
/// thread cannot wait for every copy to be gone.
pub(crate) struct Jobs<T>(Sender<Option<T>>);

impl<T> Clone for Jobs<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Jobs<T> {
    pub fn send(&self, job: T) {
        // Fails only when the thread already stopped, and then there is nothing left to do.
        let _ = self.0.send(Some(job));
    }
}

pub(crate) struct Inbox<T>(Receiver<Option<T>>);

impl<T> Inbox<T> {
    /// Sleeps until there is a job, then returns everything that is waiting, so a burst of events
    /// is handled once. `None` means stop.
    pub fn wait(&self) -> Option<Vec<T>> {
        self.and_the_rest(self.0.recv().ok()??)
    }

    /// The same, but gives up after a while with an empty list.
    pub fn wait_for(&self, time: Duration) -> Option<Vec<T>> {
        match self.0.recv_timeout(time) {
            Ok(job) => self.and_the_rest(job?),
            Err(RecvTimeoutError::Timeout) => Some(vec![]),
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    fn and_the_rest(&self, first: T) -> Option<Vec<T>> {
        let mut jobs = vec![first];
        while let Ok(job) = self.0.try_recv() {
            jobs.push(job?);
        }
        Some(jobs)
    }
}

/// Stops the thread when dropped.
pub(crate) struct Worker<T>(Jobs<T>);

impl<T: Send + 'static> Worker<T> {
    pub fn start(
        name: &'static str,
        run: impl FnOnce(Jobs<T>, Inbox<T>) -> windows::core::Result<()> + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = channel();
        let jobs = Jobs(sender);
        let worker = Self(jobs.clone());
        std::thread::Builder::new().name(name.into()).spawn(move || {
            // Never undone on purpose: Windows cleans up after the thread, and undoing it early
            // would pull Windows objects out from under the code that is still dropping them.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if let Err(error) = run(jobs, Inbox(receiver)) {
                log::error!("{name} stopped: {error}");
            }
        })?;
        Ok(worker)
    }

    pub fn send(&self, job: T) {
        self.0.send(job);
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        let _ = self.0.0.send(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_jobs_in_order_and_stops() {
        let (seen, results) = channel();
        let worker = Worker::start("test", move |_jobs, inbox| {
            while let Some(jobs) = inbox.wait() {
                jobs.into_iter().for_each(|job| seen.send(job).unwrap());
            }
            Ok(())
        })
        .unwrap();
        worker.send(1);
        worker.send(2);
        let next = || results.recv_timeout(Duration::from_secs(5));
        assert_eq!((next(), next()), (Ok(1), Ok(2)));
        drop(worker);
        assert!(next().is_err());
    }

    #[test]
    fn can_wait_for_a_while() {
        let (sender, receiver) = channel();
        let inbox = Inbox(receiver);
        assert_eq!(inbox.wait_for(Duration::from_millis(1)), Some(vec![]));
        sender.send(Some(1)).unwrap();
        sender.send(Some(2)).unwrap();
        assert_eq!(inbox.wait_for(Duration::from_secs(5)), Some(vec![1, 2]));
        sender.send(None).unwrap();
        assert_eq!(inbox.wait_for(Duration::from_secs(5)), None);
    }
}
