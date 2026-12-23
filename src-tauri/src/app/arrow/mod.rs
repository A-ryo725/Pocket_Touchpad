//! A round arrow the PC shows for a moment when a swipe went back or forward,
//! so that the person holding the phone sees it was understood.

#[cfg(any(windows, test))]
mod motion;
#[cfg(any(windows, test))]
mod paint;
#[cfg(windows)]
mod window;

#[cfg(any(windows, test))]
use std::sync::mpsc::{Receiver, SyncSender};

use crate::input::Navigation;

#[cfg(windows)]
pub use window::Arrow;

/// Only Windows is shipped so far.
#[cfg(not(windows))]
pub enum Arrow {}

#[cfg(not(windows))]
impl Arrow {
    pub fn start() -> Option<Self> {
        None
    }

    pub fn show(&self, _direction: Navigation) {
        match *self {}
    }

    pub fn close(&self) {
        match *self {}
    }
}

/// Requests the window's thread has not got to yet.
#[cfg(any(windows, test))]
const QUEUE: usize = 4;

/// Hands requests to the window's thread without ever waiting for it.
#[cfg(any(windows, test))]
struct Handoff {
    queue: SyncSender<Navigation>,
    wake: Box<dyn Fn() + Send + Sync>,
}

#[cfg(any(windows, test))]
impl Handoff {
    /// Drops the request if the queue is full or the thread is gone.
    fn send(&self, direction: Navigation) {
        if self.queue.try_send(direction).is_ok() {
            (self.wake)();
        }
    }
}

/// The newest of the waiting requests.
#[cfg(any(windows, test))]
fn latest(requests: &Receiver<Navigation>) -> Option<Navigation> {
    requests.try_iter().last()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::sync_channel;
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_full_queue_drops_requests_without_waiting() {
        let (queue, requests) = sync_channel(QUEUE);
        let woken = Arc::new(AtomicUsize::new(0));
        let count = woken.clone();
        let handoff = Handoff {
            queue,
            wake: Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }),
        };
        // Nothing is reading: a send that waited would never come back.
        for _ in 0..QUEUE {
            handoff.send(Navigation::Back);
        }
        handoff.send(Navigation::Forward);
        assert_eq!(woken.load(Ordering::SeqCst), QUEUE);
        assert_eq!(requests.try_iter().count(), QUEUE);

        handoff.send(Navigation::Back);
        handoff.send(Navigation::Forward);
        assert_eq!(latest(&requests), Some(Navigation::Forward));
        assert_eq!(latest(&requests), None);

        drop(requests);
        handoff.send(Navigation::Back);
    }
}
